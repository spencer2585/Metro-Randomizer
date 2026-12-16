//! Debug the round-trip sweep: place items by hand, sweep with nothing, list what's collected.
//!   rt_debug <logic.json> <location=item> ...
use generator::state::{fixed_contents, sweep, Placed, State};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let text = std::fs::read_to_string(&a[0]).unwrap();
    let logic = generator::Logic::from_games(&[("sm", text.as_str())]).unwrap();
    let mut contents = fixed_contents(&logic);
    for p in &a[1..] {
        let (l, i) = p.split_once('=').unwrap();
        let li = logic.location_in(0, l).unwrap_or_else(|| panic!("no {l}"));
        contents[li] = Some(Placed {
            item: logic.item_in(0, i).unwrap(),
            progression: true,
        });
    }
    let mut st = State::new(&logic);
    if std::env::var("ALL").is_ok() {
        for &(item, _, count) in &logic.pool {
            for _ in 0..count {
                st.collect(&logic, item, true);
            }
        }
    }
    let mut collected = vec![false; logic.locations.len()];
    sweep(&logic, &mut st, &contents, &mut collected);
    for (li, l) in logic.locations.iter().enumerate() {
        if collected[li] && !l.is_event() && std::env::var("ALL").is_err() {
            println!("collected {}", l.name);
        }
        if std::env::var("ALL").is_ok() && !l.is_event() && !st.can_reach_location(&logic, li) {
            println!(
                "UNREACHABLE {} in {}",
                l.name, logic.regions[l.region as usize].name
            );
        }
        if collected[li] && l.is_event() {
            println!("event {}", l.name);
        }
    }
    let n = st.regions.iter().filter(|&&r| r).count();
    println!("{n} regions usable");
}

#[allow(dead_code)]
fn unused() {}
