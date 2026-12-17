//! Games made in Metro Studio (the logic builder, its own app next to Metro).
//!
//! A Studio game is a folder of JSON files (`project`): areas and rooms with zones,
//! locations, events and entrances, items, settings, helpers, start and goal. Both
//! apps use this crate: Studio to edit the folder, Metro to play it. `convert` turns
//! a Studio game into Metro's logic (and door) files for one set of setting values,
//! which is how Metro loads a Studio game for a run.

pub mod convert;
pub mod project;

pub use convert::{convert, defaults, random_values, Converted, Values};
pub use project::Game;
