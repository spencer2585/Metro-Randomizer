//! OoT doors: the vanilla pairing must keep the game beatable.
use generator::*;
use generator::fill::{beatable_with_everything, everything_state};

fn load(game: &str, dir: &str) -> (String, String) {
    let base = concat!(env!("CARGO_MANIFEST_DIR"), "/../../modules/");
    (
        std::fs::read_to_string(format!("{base}{dir}/logic.json")).unwrap(),
        std::fs::read_to_string(format!("{base}{dir}/doors.json")).unwrap_or_else(|_| panic!("{game} doors")),
    )
}

#[test]
fn vanilla_oot_doors_are_beatable() {
    let (logic_text, doors_text) = load("soh", "oot_soh/default");
    let logic = Logic::from_games(&[("soh", logic_text.as_str())]).unwrap();
    let mut doors = Doors::default();
    doors.add(0, &doors_text).unwrap();
    let identity: Vec<usize> = (0..doors.doors.len()).collect();
    let l = doors.apply(&logic, &identity, 0).unwrap();
    let settings = Settings { seed: 1, ..Default::default() };
    if let Err(e) = beatable_with_everything(&l, &settings) {
        // which regions does the vanilla logic reach that this doesn't?
        let a = reach(&logic, &settings);
        let b = reach(&l, &settings);
        let lost: Vec<&str> = (0..logic.regions.len()).filter(|&i| a[i] && !b[i]).map(|i| logic.regions[i].name.as_str()).collect();
        panic!("{e}; lost {} regions: {:?}", lost.len(), &lost[..lost.len().min(40)]);
    }
}

fn reach(l: &Logic, settings: &Settings) -> Vec<bool> {
    let mut st = everything_state(l, settings);
    st.regions = vec![false; l.regions.len()];
    let contents = generator::state::fixed_contents(l);
    let mut collected = vec![false; l.locations.len()];
    generator::state::sweep(l, &mut st, &contents, &mut collected);
    st.regions
}

#[test]
fn shuffled_oot_doors_keep_ages_and_are_often_beatable() {
    use rand::SeedableRng;
    let (logic_text, doors_text) = load("soh", "oot_soh/default");
    let logic = Logic::from_games(&[("soh", logic_text.as_str())]).unwrap();
    let mut doors = Doors::default();
    doors.add(0, &doors_text).unwrap();
    let settings = Settings { seed: 1, ..Default::default() };
    let everything = everything_state(&logic, &settings);
    let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(5);
    let mut beatable = 0;
    for _ in 0..40 {
        let Ok((l, pairing, _)) = doors.connect(&logic, 0, &everything, None, &mut rng) else { continue };
        for (a, &b) in pairing.iter().enumerate() {
            assert!(doors.fits(a, b), "{} -> {}", doors.doors[a].name, doors.doors[b].name);
            assert_eq!(doors.doors[a].out_ages, doors.doors[b].out_ages);
        }
        if beatable_with_everything(&l, &settings).is_ok() {
            beatable += 1;
        }
    }
    // Some layouts strand a child-only spot behind a door only an adult can reach in
    // practice; generation retries those (up to 100 layouts). OoT alone (with its overworld
    // mixed in, Dec 14) gets about one in ten; with other games most layouts work.
    assert!(beatable >= 1, "no beatable layout in 40");
}
