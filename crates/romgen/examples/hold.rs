//! Dev: find the warp code in a built Gen 3 ROM and write a copy with the door hold.
//!   hold <rom in> [<rom out>]
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut rom = std::fs::read(&a[0]).unwrap();
    match romgen::gen3_hold::find(&rom) {
        Ok(f) => println!("{f:x?}"),
        Err(e) => { eprintln!("{e}"); std::process::exit(1) }
    }
    if let Some(out) = a.get(1) {
        romgen::gen3_hold::install(&mut rom).unwrap();
        std::fs::write(out, &rom).unwrap();
        println!("wrote {out}, gate {:x?}", romgen::gen3_hold::gate(&rom));
    }
}
