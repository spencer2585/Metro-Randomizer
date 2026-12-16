# tools/

Development-time Python scripts (the app never runs Python). They need an
Archipelago 0.6.8 checkout and Python 3.11+, with the FRLG apworld in
`custom_worlds/`.

| Script | What it does |
|---|---|
| `export_ap_world.py` | Runs an AP world's own code (up to `connect_entrances`) with given options and writes its regions, entrances, locations, items and every access rule as JSON. rule_builder rules (FRLG) export directly; Python lambda rules (ALttP) are converted by `ap_trace.py`. |
| `ap_trace.py` | Turns lambda rules into data: runs each rule against a fake state that answers every question both ways, keeps the combinations that make it true, and simplifies (AP logic only gets easier with more items). Used by `export_ap_world.py`. |
| `check_logic.py` | Reference rule evaluator. Checks that an export is fully reachable with the whole pool. The Rust generator's rule engine must behave exactly like this. |
| `export_soh_tables.py` | Reads SoH's source: item names/ids, every location's vanilla item and the flag that marks it collected → `soh_tables.json`. |
| `export_soh_doors.py` | OoT's shuffleable doors from SoH's entrance table, matched to the apworld logic per age → `doors.json`. |
| `make_soh_preset.py` | Builds a SoH preset's `soh_base.json` (settings block + vanilla fixed locations) from a SoH-made spoiler and `soh_overrides.json`. |
| `validate_export.py` | Compares our evaluator on the export against AP's own logic for many random item subsets. Every trial must match. |
| `export_frlg_patch.py` | FRLG only: runs AP's real ROM output for a preset and saves the option-dependent part of the patch (base patches + static tokens) plus what our Rust patcher needs to write the placement-dependent part. |
| `export_alttp_patch.py` | ALttP only: builds AP's ROM for a preset while recording every placement-dependent write, and saves the rest as a patch against the Japanese v1.0 ROM, plus item/prize addresses, the text table (with pre-encoded variants for the messages that name items or dungeons), credits scenes, and the two single-byte conditions (Uncle's sword sprite, Hera basement key flag). Refuses options it doesn't handle. |
| `alttp_ap_rom.py` | Helper: the ROM AP would build for an ALttP placement. |
| `verify_with_ap.py` | Takes spoilers made by the Rust generator (`er-gen`), one game or several, places those exact items in AP's own multiworld (one AP player per game), and asks AP whether every game is beatable with every location reachable. Game list: `verify_games.json`. |
| `verify_roms.py` | Builds the ROMs AP would make for the same multiworld and compares them with ours: FRLG byte for byte; ALttP byte for byte outside text/credits, and the text block must be AP's placement messages + the preset's text. Works for one-game and cross-game runs. |
| `poptracker.py` | Reads a PopTracker pack: its maps, its map pins, and which AP locations each pin holds (`location_mapping.lua`). |
| `export_tracker.py` | `export_tracker.py <pack dir> <preset dir>` writes the preset's `tracker.json`: for each run-map room, which pack maps to show (and how to crop them), plus a pin per item location. Run it after `export_doors.py`. The images stay in the pack. The app reads them from the project's `trackers/` folder, so put packs there under the same folder name. |
| `export_emerald_patch.py` | Emerald: the same as `export_frlg_patch.py` (one ROM revision, saved as `rev0`); read by the same Rust builder (`romgen::gen3`). |
| `export_emerald_scaling.py` | Emerald: `export_emerald_scaling.py <preset dir> <Emerald ROM>`. AP's Emerald has no level scaling, so this adds FireRed-style scaling events to the preset's logic.json (run it right after `export_ap_world.py`) and writes `scaling.json` in FireRed's format. |
| `verify_emerald_rom.py` | `verify_emerald_rom.py verify_games.json spoiler.json <Emerald ROM> ours.gba`: our Emerald ROM must equal AP's for the same multiworld (built without level scaling / trainer %, which AP's Emerald doesn't have). |
| `export_frlg_scaling.py` | FRLG only: writes the preset's `scaling.json` for level scaling. It holds the scaling locations with their vanilla levels and order, the battle events, and the ROM addresses of every trainer party, wild slot and static Pokémon. |
| `export_sm_patch.py` | Super Metroid: `export_sm_patch.py options.json <JU ROM> <preset dir>` builds AP's ROM for the preset (VARIA + AP's multiworld basepatch) and saves it as `static.bsdiff4`, plus `patch.json` (what `romgen::sm` rewrites per run: item table, other games' item names, player tables, item PLMs, the Morph Ball eye, the credits spoiler) and `ap_items.json` (AP's item/location ids and the item pool, for `export_sm_logic.py`). |
| `sm_ap_rom.py` | Helper: the ROM AP would build for an SM placement (used by `export_sm_patch.py` and for checking `sm-rom` against AP). |
| `export_sm_logic.py` | Super Metroid: `export_sm_logic.py <sm-json-data checkout> <preset dir>` writes `logic.json` and `doors.json` from sm-json-data's rooms, for the skill level in the preset's `skill.json`. Run it after `export_sm_patch.py`. |
| `verify_frlg_rom.py`, `verify_alttp_rom.py` | Old single-game versions, replaced by `verify_roms.py`. Safe to delete. |

```
cd Archipelago-0.6.8
set PYTHONPATH=%CD%
set P=..\app\modules\pokemon_frlg\firered
rem logic.json is exported with level scaling on (adds AP's scaling events); the patch is not
python -c "import json; o=json.load(open(r'%P%\options.json')); o['level_scaling']=1; json.dump(o, open('logic_options.json','w'))"
python ..\app\tools\export_ap_world.py "Pokemon FireRed and LeafGreen" %P%\logic.json logic_options.json < NUL
python ..\app\tools\export_frlg_patch.py %P%\options.json %P% < NUL
python ..\app\tools\export_frlg_scaling.py %P%\options.json %P% < NUL
python ..\app\tools\check_logic.py %P%\logic.json
python ..\app\tools\validate_export.py "Pokemon FireRed and LeafGreen" %P%\logic.json %P%\options.json 40 < NUL
```

Emerald (`export_doors.py` needs the ROM: door types come from the map headers):

```
set P=..\app\modules\pokemon_emerald\emerald
set R="<your Emerald ROM>"
python ..\app\tools\export_ap_world.py "Pokemon Emerald" %P%\logic.json %P%\options.json < NUL
python ..\app\tools\export_emerald_scaling.py %P% %R% < NUL
python ..\app\tools\export_emerald_patch.py %P%\options.json %P% < NUL
python ..\app\tools\export_doors.py "Pokemon Emerald" %P% --rom %R% < NUL
python ..\app\tools\export_tracker.py ..\trackers\Archipelago-Emerald-AP-Tracker-v.2.1.1 %P%
```

Super Metroid (the logic comes from sm-json-data, not AP; AP only gives the ROM):

```
set P=..\app\modules\super_metroid\casual
set R="<your Super Metroid (JU) ROM>"
python ..\app\tools\export_sm_patch.py %P%\options.json %R% %P% < NUL
python ..\app\tools\export_sm_logic.py <sm-json-data checkout> %P%
python ..\app\tools\check_logic.py %P%\logic.json
```

Generate seeds with the Rust generator (any mix of games) and have AP verify them:

```
cd app
set M=modules
cargo run --release -p generator --bin er-gen -- 42 seed42.json frlg=%M%\pokemon_frlg\firered\logic.json alttp=%M%\alttp\open\logic.json
cargo run --release -p romgen --bin gen3-rom -- %M%\pokemon_frlg\firered "<your FireRed ROM>" seed42.json seed42.gba
cargo run --release -p romgen --bin alttp-rom -- %M%\alttp\open "<JP ALttP ROM>" seed42.json seed42.sfc
cd ..\Archipelago-0.6.8
python ..\app\tools\verify_with_ap.py ..\app\tools\verify_games.json ..\app\seed42.json < NUL
python ..\app\tools\verify_roms.py ..\app\seed42.json ..\app\%M%\pokemon_frlg\firered\options.json "<your FireRed ROM>" ..\app\seed42.gba ..\app\%M%\alttp\open\options.json "<JP ALttP ROM>" ..\app\seed42.sfc ..\app\%M%\alttp\open < NUL
```

For a one-game seed, pass only that game to `er-gen` and `-` for the other game's ROM paths in `verify_roms.py`.

(`< NUL` matters: AP's startup can wait for keyboard input otherwise.)

## Modules

Each game is a folder under `modules/` with a `game.json` (crates/modules): name,
how it runs, ROM recognition, presets (with slot names), the options shown when
making a run, and the names of its code (adapter, ROM builder, runner). The app
finds modules by scanning for `game.json`; nothing else lists games.

Adding a game:
1. `modules/<folder>/game.json` and a preset folder with the exported data below.
2. Its adapter in crates/session (`adapter_for` + `ADAPTERS`) and its ROM builder
   in `runs.rs` (`create` + `BUILDERS`), under the names game.json gives.
3. `cargo test`: the module check (src-tauri/src/module_check.rs) loads every
   module and preset and checks logic, doors, rooms and tracker data, and that
   seeds generate on their own and with every other game.

Bump a module's `data_version` in game.json whenever its data changes meaning
(renamed rooms, changed locations). Runs record it, and older runs open with a note.
Every data file has a `"format"`; the app refuses a newer format than it reads
(`modules::formats`).

## Presets

A preset is a folder under `modules/<game>/<preset>/`: `options.json` (the AP options
it was exported with), `logic.json`, and for FRLG the patch data (`patch.json`,
`static_tokens_rev*.bin`, `base_patch_rev*.bsdiff4`). Re-run both exporters after
changing a preset's options.

ALttP (preset `alttp/open`, needs the Japanese v1.0 ROM):

```
set P=..\app\modules\alttp\open
set JP=..\roms\Zelda no Densetsu - Kamigami no Triforce (Japan).sfc
python ..\app\tools\export_ap_world.py "A Link to the Past" %P%\logic.json %P%\options.json < NUL
python ..\app\tools\export_alttp_patch.py %P%\options.json "%JP%" %P% < NUL
python ..\app\tools\validate_export.py "A Link to the Past" %P%\logic.json %P%\options.json 60 < NUL
```

## Export format (v2)

```jsonc
{
  "format": 2, "game": "...", "options": { ...the option values this was exported with... },
  "start_region": "Title Screen",
  "completion": <rule>,
  "precollected": ["Pokedex", ...],     // start with these
  "prefill_items": [...],               // placed first (ALttP prizes + dungeon items)
  "collect_effects": {                  // copy i adds list i instead of itself
    "Progressive Glove": [["Power Glove"], ["Titans Mitts"]],
    "Absol": [["Absol", "Teach Cut", ...]]
  },
  "item_locations": { "Crystal 1": ["Desert Palace - Prize", ...] },  // item may only go here
  "regions":   [{ "name", "exits": [{ "name", "to", "rule" }], "locations": [...] }],
  "locations": [{ "name", "id" (null = event), "region", "rule",
                  "event_item"?, "locked_item"?, "allowed_items"?, "forbidden_items"? }],
  "items":     [{ "name", "id", "classification" }],
  "pool":      [{ "name", "classification", "count" }]   // classification is per copy
}
```

Like AP's state, collecting a non-progression copy of an item adds nothing.

Rules are AP rule_builder primitives: `True_`, `False_`, `Has`, `HasAll`, `HasAny`,
`HasAllCounts`, `HasAnyCount`, `HasFromList`, `HasFromListUnique`, `HasGroup`,
`HasGroupUnique`, `And`, `Or`, `AtLeast`, `CanReachRegion`, plus three of ours:
`CountGroups` (N distinct groups satisfied), `Not`, and `Flag` (a setting our
generator decides, e.g. `entrances_randomized`). See `check_logic.py` for exact meanings.

## Play-session checks (Rust, no Python)

`crates/session/examples/`:
- `reach`: mashes buttons until a game is playable, then saves a state.
- `peek`: loads a state, runs N frames, writes a screenshot.
- `sim`: runs a 2-game session against both real cores. It fakes one check in each game, lets the items be handed over and taken, re-sends after a state reload, replays the log and sets the goals.

## Door shuffle

- `export_doors.py "<AP game>" <preset dir>` writes the preset's `doors.json`: shufflable door pairs (outside exit and inside exit from our logic, building or dungeon), plus the runtime ids. For FireRed that's the warp destination of each side. For ALttP it's the entrance id and the exit room. ALttP only has doors whose way out goes through the exit table: dungeons and caves with more than one door. Single-door houses and caves send you back out using a saved copy of where you came in, and we can't fake that yet.
- `check_door_seed.py spoiler.json frlg=<preset> alttp=<preset>` re-plays a door-shuffled seed with the reference evaluator, without AP (AP can't link doors between games). It starts in the starting game, follows the doors and collects items. Every goal and every location must be reached.

In-game checks (`crates/session/examples/`):
- `fdoors`: every FireRed door side, by pointing a starting warp at it.
- `zdoors`: every ALttP door. It enters by entrance id, walks out and leaves by room id, and the two exits must match.
- `doorsim` / `doorsim2`: full round trips through a real door run with both cores. They cover first visits, freezing, switching and coming back.
- `zwatch`: logs ALttP's mode, entrance, room and area while you drive Link with inputs.
- `follow`: following the player for the run map (walking, unshuffled doors, a respawn), in the start game.
- `prepsim`: preparing a game (its opening played to its first door) plus suspend/resume, in either starting game.
- `film <core> <rom> <out dir> <script> [every N]`: runs a button script and saves numbered screenshots (used to find the FireRed opening's menus).

### Level scaling check

Level scaling and trainer level % are checked byte for byte against AP:
1. Generate with `er-gen --scale`.
2. Build with `gen3-rom ... [trainer level %]`.
3. Run `verify_roms.py`, giving it FRLG options with `"level_scaling": 1` (and `"modify_trainer_levels"` if you changed it).

AP then runs its own level_scaling over our placements. The exp multiplier works the same way, through `game_options: {"Experience Multiplier": N}` and the 7th `gen3-rom` argument. Checked: FRLG alone at 100%, at 137%, and at 120% with 250% exp, and FRLG + ALttP (spheres cross games). All identical to AP.

### Tracker maps (run map room view)

Put the PopTracker packs in the project's `trackers/` folder:
```
python ..\app\tools\export_doors.py "A Link to the Past" ..\app\modules\alttp\open --tracker ..\trackers\alttp-ap-tracker-v0.5.1 < NUL
python ..\app\tools\export_tracker.py ..\trackers\alttp-ap-tracker-v0.5.1 ..\app\modules\alttp\open
python ..\app\tools\export_doors.py "Pokemon FireRed and LeafGreen" ..\app\modules\pokemon_frlg\firered < NUL
python ..\app\tools\export_tracker.py ..\trackers\pokemon-frlg-tracker ..\app\modules\pokemon_frlg\firered
python ..\app\tools\export_tracker.py ..\trackers\ship-of-harkinian-ap-tracker-1.0.2 ..\app\modules\oot_soh\default --named-maps
```
ALttP's `export_doors.py` needs the pack: AP has one region for each whole world, so the pins say which area an overworld item is in.

### Ship of Harkinian (OoT)

Put `oot_soh.apworld` in Archipelago's `worlds` folder, unzipped as `worlds/oot_soh`. Then:
```
set P=..\app\modules\oot_soh\default
python ..\app\tools\export_ap_world.py "Ship of Harkinian" %P%\logic.json %P%\options.json < NUL
python ..\app\tools\validate_export.py "Ship of Harkinian" %P%\logic.json %P%\options.json 40 < NUL
```
The export splits every region by Link's age; see DESIGN.md section 25.

SoH-side data (needs a SoH 9.3.2 source checkout, tag `9.3.2`):
```
python ..\app\tools\export_soh_tables.py <soh checkout> ..\app\modules\oot_soh\soh_tables.json
python ..\app\tools\make_soh_preset.py <a SoH-generated default spoiler.json> %P%
```
`export_soh_doors.py <soh checkout> %P%` writes `%P%\doors.json` (OoT's doors for door runs, see DESIGN.md section 27).

`make_soh_preset.py` applies `%P%\soh_overrides.json` (apworld options → SoH settings) and writes `%P%\soh_base.json`.

To try a seed in SoH by hand:
```
cargo run --release -p generator --bin er-gen -- 1 seed1.json soh=%P%\logic.json
cargo run --release -p romgen --bin soh-spoiler -- %P% seed1.json er_seed1.json
```
Drag `er_seed1.json` onto the SoH window, then start a new randomizer file.
