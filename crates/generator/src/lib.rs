//! The ER randomizer generator: logic engine + item fill.
//!
//! `logic` loads an exported logic file (app/tools/README.md describes the format),
//! `state` evaluates rules and sweeps reachability, `fill` places items.

pub mod doors;
pub mod fill;
pub mod logic;
pub mod state;

pub use doors::{DoorLink, DoorOptions, DoorRef, Doors, OneWayLink, Scope};
pub use fill::{generate, generate_with_doors, Output, Placement, ScalingRequest, Settings, Spoiler};
pub use logic::Logic;
