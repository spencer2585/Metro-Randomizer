//! The game catalog: every module's game.json (see crates/modules), loaded once at
//! startup. Nothing in the app lists games by hand; per-game code is looked up by
//! the names a manifest gives (adapter, builder, runner).

use modules::{Manifest, Runs};
use std::sync::OnceLock;

/// A ROM dump we recognise by hash.
pub struct KnownRom {
    pub sha1: Option<&'static str>,
    pub md5: Option<&'static str>,
    pub label: &'static str,
    /// Whether the randomizer will be able to patch this version.
    pub rando_ready: bool,
    pub note: Option<&'static str>,
}

/// A game, as the app uses it (borrowed from its manifest for the app's lifetime).
pub struct GameDef {
    pub id: &'static str,
    pub name: &'static str,
    pub platform: &'static str,
    /// libretro core name, e.g. "mgba" -> mgba_libretro.dll ("" for external games).
    pub core: &'static str,
    pub rom_exts: Vec<&'static str>,
    /// Console address of main RAM (used if the core has no memory map).
    pub ram_base: usize,
    pub known_roms: Vec<KnownRom>,
    /// Card colours for the library grid (also the fallback when there's no box art).
    pub colors: (&'static str, &'static str),
    /// Box art from the libretro thumbnail database: the system folder, then
    /// (text the installed ROM's label must contain, No-Intro title).
    pub art_system: &'static str,
    pub art_titles: Vec<(&'static str, &'static str)>,
    /// Runs as its own program (no core). Its "ROM" is the program the player
    /// points us at, used where it is (not copied).
    pub external: bool,
    pub manifest: &'static Manifest,
}

impl GameDef {
    /// What the ROM header says this is, if it looks like this game.
    pub fn header_check(&self, rom: &[u8]) -> Option<&'static str> {
        self.manifest.header_label(rom)
    }

    /// The program that runs an external game ("soh").
    pub fn runner(&self) -> Option<&'static str> {
        match &self.manifest.runs {
            Runs::External { runner, .. } => Some(runner),
            Runs::Core { .. } => None,
        }
    }
}

fn from_manifest(m: &'static Manifest) -> GameDef {
    let (core, ram_base) = match &m.runs {
        Runs::Core { core, ram_base, .. } => (core.as_str(), *ram_base),
        Runs::External { .. } => ("", 0),
    };
    GameDef {
        id: &m.id,
        name: &m.name,
        platform: m.platform(),
        core,
        rom_exts: m.rom.exts.iter().map(String::as_str).collect(),
        ram_base,
        known_roms: m
            .rom
            .known
            .iter()
            .map(|k| KnownRom {
                sha1: k.sha1.as_deref(),
                md5: k.md5.as_deref(),
                label: &k.label,
                rando_ready: k.rando_ready,
                note: k.note.as_deref(),
            })
            .collect(),
        colors: (&m.colors[0], &m.colors[1]),
        art_system: &m.art.system,
        art_titles: m.art.titles.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect(),
        external: m.external(),
        manifest: m,
    }
}

/// Every game, sorted by id. A broken module is reported and left out, so one bad
/// game.json doesn't take the app down.
pub fn all() -> &'static [GameDef] {
    static GAMES: OnceLock<Vec<GameDef>> = OnceLock::new();
    GAMES.get_or_init(|| {
        let dir = crate::runs::modules_dir();
        let mut out = Vec::new();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            eprintln!("no modules folder at {}", dir.display());
            return out;
        };
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.join("game.json").is_file()).collect();
        dirs.sort();
        for d in dirs {
            match Manifest::load(&d) {
                Ok(m) => out.push(from_manifest(Box::leak(Box::new(m)))),
                Err(e) => eprintln!("skipping module: {e}"),
            }
        }
        out.sort_by_key(|g| g.id);
        out
    })
}

pub fn find(id: &str) -> Option<&'static GameDef> {
    all().iter().find(|g| g.id == id)
}
