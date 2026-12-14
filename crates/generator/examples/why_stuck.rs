//! Debug: rebuild a run's door layout from its spoiler and show how logic reaches
//! things in sphere 0 (path from the start, with the doors taken).
//! cargo run -p generator --example why_stuck -- <spoiler.json> <target region substring>...
use generator::logic::RegionId;
use generator::state::{fixed_contents, sweep, State};
use generator::*;
use std::collections::{HashMap, VecDeque};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let spoiler: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&args[1]).unwrap()).unwrap();
    let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/");
    let dirs = [("alttp", "alttp/open"), ("frlg", "pokemon_frlg/firered"), ("soh", "oot_soh/default")];
    let order: Vec<String> = spoiler["games"].as_array().unwrap().iter().map(|g| g["id"].as_str().unwrap_or(g.as_str().unwrap_or("")).to_string()).collect();
    eprintln!("games {order:?}");
    let texts: Vec<(String, String, String)> = order
        .iter()
        .map(|id| {
            let d = dirs.iter().find(|x| x.0 == id).unwrap().1;
            (id.clone(), std::fs::read_to_string(format!("{base}{d}/logic.json")).unwrap(), std::fs::read_to_string(format!("{base}{d}/doors.json")).unwrap())
        })
        .collect();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|t| (t.0.as_str(), t.1.as_str())).collect();
    let logic = Logic::from_games(&pairs).unwrap();
    let mut doors = Doors::default();
    for (i, t) in texts.iter().enumerate() {
        doors.add(i as u16, &t.2).unwrap();
    }
    let idx = |game: &str, name: &str| {
        let gi = order.iter().position(|g| g == game).unwrap() as u16;
        doors.doors.iter().position(|d| d.game == gi && d.name == name).unwrap_or_else(|| panic!("{game} {name}"))
    };
    let mut pairing = vec![usize::MAX; doors.doors.len()];
    for l in spoiler["doors"].as_array().unwrap() {
        let a = idx(l["from_game"].as_str().unwrap(), l["from"].as_str().unwrap());
        let b = idx(l["to_game"].as_str().unwrap(), l["to"].as_str().unwrap());
        pairing[a] = b;
    }
    assert!(pairing.iter().all(|&p| p != usize::MAX));
    let start = order.iter().position(|g| g == spoiler["start_game"].as_str().unwrap()).unwrap() as u16;
    let l = doors.apply(&logic, &pairing, start).unwrap();

    let mut st = State::new(&l);
    for &i in &l.precollected {
        st.collect(&l, i, true);
    }
    let contents = fixed_contents(&l);
    let mut collected = vec![false; l.locations.len()];
    sweep(&l, &mut st, &contents, &mut collected);
    eprintln!("sphere 0 regions: {}", st.regions.iter().filter(|&&r| r).count());

    // BFS for paths
    let mut prev: HashMap<RegionId, (RegionId, String)> = HashMap::new();
    let mut q = VecDeque::from([l.start]);
    let mut seen = vec![false; l.regions.len()];
    seen[l.start as usize] = true;
    while let Some(r) = q.pop_front() {
        for e in &l.regions[r as usize].exits {
            let Some(t) = e.to else { continue };
            if !seen[t as usize] && st.eval(&e.rule) {
                seen[t as usize] = true;
                prev.insert(t, (r, e.name.clone()));
                q.push_back(t);
            }
        }
    }
    for target in &args[2..] {
        let Some(t) = (0..l.regions.len()).find(|&i| seen[i] && l.regions[i].name.contains(target.as_str())) else {
            println!("== {target}: not reachable in sphere 0");
            continue;
        };
        println!("== {} ({})", l.regions[t].name, order[l.regions[t].game as usize]);
        let mut path = vec![];
        let mut c = t as RegionId;
        while let Some((p, e)) = prev.get(&c) {
            path.push(format!("  {} [{}] --{}--> {}", l.regions[*p as usize].name, order[l.regions[*p as usize].game as usize], e, l.regions[c as usize].name));
            c = *p;
        }
        path.reverse();
        for p in path {
            println!("{p}");
        }
    }
}
