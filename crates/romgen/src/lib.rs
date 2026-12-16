//! Builds playable ROMs for generated runs.
//!
//! `ap_patch` has the generic pieces (bsdiff4, AP token lists); each game gets a
//! module that turns a preset + item placements into a ROM.
//!
//! A run is like an AP multiworld where each game is one "player" (slot). Items
//! from another slot show up as that game's "AP item" and are delivered at runtime.

pub mod alttp;
pub mod alttp_text;
pub mod ap_patch;
pub mod gen3;
pub mod gen3_hold;
pub mod gen3_levels;
pub mod sm;
pub mod soh;

/// The slots (games) of a run, as AP player numbers 1..=n.
pub struct Slots {
    /// This ROM's slot number (1-based).
    pub me: usize,
    /// Display name of each slot, index = slot number - 1. Shown in-game
    /// ("found ALttP's Hookshot", "Hookshot for FireRed").
    pub names: Vec<String>,
}

/// One of this game's locations and what it holds.
pub struct RomItem {
    pub location: String,
    pub item: String,
    /// Slot the item belongs to.
    pub owner: usize,
    /// AP item id in the owner's game (some ALttP texts look items up by code).
    pub code: Option<i64>,
    pub trap: bool,
    /// Whether this copy is progression (SM's item table records it).
    pub progression: bool,
}

impl Slots {
    pub fn name(&self, slot: usize) -> &str {
        self.names.get(slot.wrapping_sub(1)).map(String::as_str).unwrap_or("Player")
    }
}

/// What one game's ROM needs from a spoiler: its locations' items, the slots
/// (one per game, in spoiler order, named by `slot_names`), and its own items
/// that ended up in other games.
pub fn from_spoiler(spoiler: &generator::Spoiler, game: &str, slot_names: &[String]) -> (Vec<RomItem>, Slots, Vec<alttp::Elsewhere>) {
    let slot_of = |g: &str| spoiler.games.iter().position(|x| x == g).map(|i| i + 1).unwrap_or(0);
    let items = spoiler
        .placements
        .iter()
        .filter(|p| p.game == game)
        .map(|p| RomItem {
            location: p.location.clone(),
            item: p.item.clone(),
            owner: slot_of(&p.item_game),
            code: p.item_id,
            trap: p.trap,
            progression: p.progression,
        })
        .collect();
    let elsewhere = spoiler
        .placements
        .iter()
        .filter(|p| p.item_game == game && p.game != game)
        .map(|p| alttp::Elsewhere { slot: slot_of(&p.game), location: p.location.clone(), item: p.item.clone() })
        .collect();
    (items, Slots { me: slot_of(game), names: slot_names.to_vec() }, elsewhere)
}
