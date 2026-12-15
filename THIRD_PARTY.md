# Third-party material

Metro's own code is under the MIT License (see `LICENSE`). Some files in this
repository came from other projects, or were generated from them. Those files keep their
own authors and licenses, listed here.

No game ROMs or game assets are included. Players supply their own ROMs.

## Included in this repository

### Logic, locations, items and patches: from Archipelago worlds

The files in `modules/*/*/` (`logic.json`, `doors.json`, `patch.json`, `options.json`,
`scaling.json`, `*.bsdiff4`, `*.bin`) were exported from Archipelago worlds by the scripts
in `tools/`. The app reads them but never runs Archipelago.

| Module | Source | Authors | License |
|---|---|---|---|
| `modules/alttp` | Archipelago, `worlds/alttp` (A Link to the Past) | Archipelago contributors | MIT |
| `modules/pokemon_emerald` | Archipelago, `worlds/pokemon_emerald` | Zunawe and Archipelago contributors | MIT |
| `modules/pokemon_frlg` | Pokémon FireRed and LeafGreen apworld, v1.1.5 | Vyneras | TODO: check the world's repository |
| `modules/oot_soh` | Ship of Harkinian apworld, v1.4.1 | aMannus, jeromkiller, ScipioWright and the other contributors listed in the apworld | TODO: check the world's repository |

Archipelago: <https://github.com/ArchipelagoMW/Archipelago>. MIT License, Copyright (c) 2017 LLCoolDave.

The Pokémon base patches (`base_patch_*.bsdiff4`) and ALttP's `static.bsdiff4` are taken
unchanged from those worlds, which publish them as part of their apworlds.

### Map data: from PopTracker packs

Each module's `tracker.json` holds room layouts and location pin positions, generated
from a PopTracker pack by `tools/export_tracker.py`. The map images the app shows for
ALttP, Emerald and Ocarina of Time are copied unchanged from those packs into
`trackers/<pack>/`, with each pack's `LICENSE`. FireRed's images aren't included: the app
shows them from the player's own copy of the pack.

| Module | Pack | Authors | License |
|---|---|---|---|
| `modules/alttp` | A Link to the Past Archipelago, v0.5.1 | StripesOO7 (based on EmoSaru's pack) | MIT, Copyright (c) 2019 EmoSaru |
| `modules/pokemon_emerald` | Pokémon Emerald AP Tracker, v2.1.1 | Seto10987, palex00, Vyneras | MIT, Copyright (c) 2024 seto10987 |
| `modules/pokemon_frlg` | Pokémon FireRed/LeafGreen Tracker, v4.1.3 | Vyneras | TODO: the pack has no LICENSE file; ask the author |
| `modules/oot_soh` | Ship of Harkinian Archipelago, v1.0.2 | OnlySpaghettiCode | MIT, Copyright (c) 2026 OnlySpaghettiCode |

## Downloaded by the app, not included

| What | Where from | License |
|---|---|---|
| mGBA libretro core (FireRed, Emerald) | libretro buildbot | MPL-2.0 |
| Snes9x libretro core (ALttP) | libretro buildbot | Snes9x license (free, non-commercial use) |
| Ship of Harkinian, Metro build (OoT) | <https://github.com/spencer2585/Shipwright-Metro> | the Ship of Harkinian project's licenses |

## Libraries

The program includes SDL2 (zlib License, Copyright (C) 1997-2023 Sam Lantinga), built from
source and linked in, to read controllers.
`src-tauri/gamecontrollerdb.txt` is the SDL Game Controller DB
(https://github.com/mdqinc/SDL_GameControllerDB, zlib License, Copyright (C) 1997-2025 Sam
Lantinga), built into the program so SDL knows more controllers' layouts.

The app is built with Tauri, React and other Rust crates and npm packages, listed in
`Cargo.lock` and `package-lock.json`. Each is under its own license, mostly MIT and/or
Apache-2.0.
