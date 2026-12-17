# ER Randomizer — Design Doc

A personal cross-game randomizer, inspired by Archipelago but not built on it.
For use inside a friend group, not public release.

**Goals**
- Generation much faster than AP
- One polished, all-in-one app (setup, generation, play, tracking)
- **Cross-game entrance randomization**: an exit in one game can lead to an entrance in another
- Modular games: once the core works, new games are added without core changes

Status legend: **Decided** = agreed · **Proposed** = suggested, not yet confirmed · **Open** = still to discuss

---

## 1. Scope

| Item | Status |
|---|---|
| Single-player first; built so multiplayer can be added later | Decided |
| Closed project (friend group): the rule set and modules can change freely, no backward-compatibility burden | Decided |
| Cross-game entrances only link one player's own games (matters once multiplayer exists) | Proposed |

## 2. Starting games and build order

| Step | What | Status |
|---|---|---|
| 1 | **Pokémon FireRed/LeafGreen** (GBA, libretro core) | Decided |
| 2 | **A Link to the Past** (SNES, libretro core) | Decided |
| 3 | Core pieces built from the ground up: generator → launcher → cross-game ER | Decided |
| 4 | Single-game ER for each game in our generator, checked against AP's output, *before* cross-game ER | Proposed |
| 5 | A third game that uses a different method (PC game / injection / mod loader) | Decided (game Open) |

**Why these two:** both have existing AP worlds with item and entrance logic to build from, they're on different consoles and engines (a real test of modularity), and both run as libretro cores inside our app (one emulation layer covers both).

**Things to check before relying on them**
- [ ] Which entrances the current FRLG AP world actually shuffles, and how complete it is
- [ ] Whether ALttP's ER is written into the ROM at patch time or redirected in memory (affects the cross-game hook)
- [ ] Licenses of each AP world and any ROM patch or base randomizer it depends on
- [ ] Where each game decides an entrance's destination at runtime (first RE task for cross-game ER)

**Prior art to study:** GBAXG (FireRed/Emerald/Crystal Dust cross-region map rando, single merged ROM) and SMZ3 (ALttP + Super Metroid, single merged ROM). Neither switches between separate games, but both handle logic that spans games.

**Game-specific concern:** Pokémon levels. "Reachable" isn't the same as "survivable" once ER can drop a player into late-game areas. Approach (level scaling, soft logic, etc.) is **Open**.

## 3. Architecture

```
┌──────────────────────────── App (Tauri) ─────────────────────────────┐
│  UI (React/TS)  ◄──►  Core (Rust)                                     │
│   + overlays          ├─ Module loader                                │
│                       ├─ Generator (fill + ER)                        │
│                       ├─ Session (event log, item routing)            │
│                       ├─ Game switcher                                │
│                       └─ Emulation host: libretro cores, in-process   │
│                          (GBA core → FRLG, SNES core → ALttP)         │
└───────────────────────────────┬───────────────────────────────────────┘
                                │ local socket protocol (external games only)
                     (future) PC game adapters:
                     injector / mod loader + overlay window
```

| Item | Status |
|---|---|
| Rust core / generator | Proposed |
| Tauri app with React/TS frontend | Proposed |
| **Emulated games run inside our app via libretro cores** (not BizHawk) | Decided |
| PC games run externally; adapters talk to the core over one local socket protocol | Proposed |
| Overlays: drawn directly over our own game view for emulated games; for PC games, a transparent, click-through, always-on-top window that follows the game window | Decided (emulated) / Proposed (PC) |

**Why libretro:** cross-game switching becomes pausing one core and resuming another in the same process (near-instant, no juggling external programs), overlays are trivial, and save states, RAM access and input are fully under our control. Cost: we build a small emulator frontend (video, audio, input, controller config) and can't reuse BizHawk Lua tooling.

## 4. Game modules

Each game is a module with two halves.

**Generation half (static data, read by the core)**
- Items, locations, regions, entrances
- Logic in our declarative format
- Option definitions (type, range, defaults), which the UI uses to build its controls automatically

**Runtime half (client adapter)**
- Send item, report location checked
- Report "player used exit X"; place player at entrance Y
- Declares **capability flags**, e.g. `items`, `entrance_detect`, `teleport_to_entrance`, `suspend_resume`

A game's entrances only join the cross-game pool if its adapter supports the needed capabilities. Otherwise it still works for item rando with self-contained entrances.

| Item | Status |
|---|---|
| Two-half module structure | Done (Dec 11): game.json manifest + named code, see section 29 |
| Capability flags | Proposed (next: with mixed door/no-door runs) |
| Options UI generated from module option schemas | Done (Dec 11), section 29 |

## 5. Logic format

Declarative (rules as data, not code), so the generator can compile logic into a graph and track state incrementally.

**Approach (Decided):** start with a fixed set of rule types covering the first 2–3 games; add a new rule type only when a new game actually needs one. New rule types must be additive (they plug in without disturbing existing ones).

**Proposed starting rule types**
- `has(item)` / `has(item, count)`
- `and` / `or`
- `can_reach(region)`
- `event(flag)` (boss defeated, water drained, etc.)
- `option(name, value)` (rule only applies when a setting is on)

Escape hatch for logic too unusual for data (e.g. sandboxed scripting): **Open**. Current lean is to extend the rule set instead.

## 6. Generation

- Fill over all included games together, in Rust
- Entrance rando per game, plus cross-game pools when enabled
- Players treated as a list from day one (only one for now)
- Output: a run folder (see §8) and a spoiler log

Which ALttP ER modes to support: start with one simple mode, add others later (**Proposed**).

## 7. UI

**Library tab (Decided)**
- Grid of all available games; games not set up are greyed out
- Clicking one that isn't set up opens a setup walkthrough
- ROM games: drag in the ROM; the needed libretro core is downloaded automatically

**Proposed additions**
- Verify ROMs by hash; clear message on the wrong region or revision
- Dependencies (libretro cores, later mod loaders etc.) set up separately from games and shared between them
- Auto-downloaded tools stored in the app's own folder at a pinned version (check each license allows this). ROMs always come from the user.
- Card states: not set up / ready / needs attention

**Runs tab (Decided)**
- List of generated runs; clicking one resumes where you left off
- "Generate new run": pick games → per-game options → global options (e.g. cross-game ER on/off, which pools mix) → generate

**Proposed additions**
- Built-in tracker per run (reachable locations, discovered entrances, across all games)
- Saveable option presets

## 8. Runs, sessions and saves

- A **run** is a folder: seed data, patched ROMs, each game's save data, which game is active and where the player is
- Resume = open the active game at its save
- Progress stored as an **append-only event log** (checks, items received, entrances discovered); current state comes from replaying it

| Item | Status |
|---|---|
| Run folder layout | Proposed (details Open) |
| Event log as source of truth | Proposed |

## 9. Multiplayer-ready rules (build now, use later)

- Every item, location and entrance has a player ID, even with one player
- Game adapters never change run state directly; they message a **session** that routes items. In single-player it runs locally; for multiplayer the same session moves to a server.
- Generator never hardcodes one player

Deferred: networking, hosting/joining, accounts, hints, chat.

## 10. How we work

- Foundational decisions are made together: logic format, module interface, session/event log, run folder layout
- Claude writes most of the code; Spencer can dig into any part at any time
- Claude does all the coding for now (**Decided**)

## 11. First technical spike: DONE (Dec 2026)

Result: all five points work on Windows: 60 fps through the canvas, clean audio, instant switching, live RAM read/write, save states, plus in-game (battery) saves persisted to disk. Code in `spike/` (`crates/retro-host` is the reusable libretro frontend).

What was proven:
1. Load a GBA core and an SNES core from Rust; boot FRLG and ALttP
2. Get frames on screen with good frame pacing and audio. Retro resolutions are tiny (240×160, 256×224), so the first try is drawing frames to a canvas in the webview, which would let overlays be plain HTML on top. Fallback: a native GPU surface under a transparent webview.
3. Keyboard/controller input
4. Read and write game RAM through the core (needed for item/location/entrance hooks)
5. Save and load states; switch between the two games while both stay loaded

## 12. Open questions

1. Logic escape hatch: rule set only, or sandboxed scripting for edge cases?
2. Pokémon level/survivability logic approach
3. Third game choice
4. Run folder layout details
5. App/project name

## 13. Generator decisions (Dec 2026)

**Decided**
- **Item delivery:** reuse each AP world's base ROM patch and its RAM protocol (FRLG: `gArchipelagoReceivedItem` + save-block flags; ALttP: SNI-style WRAM receive queue). Our session plays the client role.
- **Getting AP logic:**
  - FRLG: automatic export from AP's own world code (`app/tools/export_ap_world.py`). FRLG uses AP's rule_builder, so rules export as data. **Validated:** 40/40 random item subsets reach exactly the same locations as AP itself.
  - ALttP: static data exported automatically; rules (≈590 lambdas) converted with help and reviewed. After FRLG works end to end.
  - Python is a dev-time tool only.
- **Logic format:** AP rule_builder primitives as JSON (see `app/tools/README.md`), plus `CountGroups`, `Not`, `Flag`. Collecting an item can imply others (`implied_items`, needed for FRLG's HM logic).
- **World graph:** AP's regions / entrances / locations model.
- **Cross-game ER v1:** building + dungeon entrances only, coupled, type-matched.

**Found during the FRLG export (affects options)**
- FRLG's options are applied in Python while the world is built (e.g. which badge each HM needs), so an export is tied to one set of options. Exports become **presets**, not one file with options inside.
- Options that randomize game data (wild Pokémon, starters, TM/HM compatibility) change the logic per seed and the ROM must match, which would need Python at generation time. v1 supports only options that don't randomize game data.

**Open:** run folder layout; which option presets to ship first.

## 14. Runs on disk + ROM building (Dec 2026)

**Decided:** one folder per run in the app data folder: `run.json` (seed, games, presets, generator version, logic hashes), `spoiler.json` (hidden in the UI until revealed), `events.jsonl` (append-only log), `games/<game>/` (patched ROM stored per run, in-game save, states). Saves and states live per run. Item delivery follows AP's received-item-count model. Names: auto (date + games + id) with an optional custom name.

**Built:** Generate in the app writes a run folder and plays it. FRLG ROMs are built in Rust from the user's ROM + AP's base patch + precomputed option tokens + placement writes, and come out **byte-identical to AP's own ROM** for the same placements (verified on 5 seeds). Presets live in `app/modules/<game>/<preset>/`.

**Not yet supported in FRLG presets:** remote items, item ball appearance, level scaling, trainersanity, shuffled shops / shop prices (the exporter refuses them until the Rust patcher handles them).

## 15. A Link to the Past (Dec 2026)

**Logic: no hand-porting needed.** ALttP's ~660 Python lambda rules are turned into data automatically by `app/tools/ap_trace.py`: each rule runs against a fake game state that answers every question both ways, and the true combinations become the rule (AP logic only gets easier with more items, so this is exact). **Validated:** 60/60 random item subsets reach exactly what AP says.

**Format v2** (both games re-exported): pool classification is per copy (ALttP marks one heart container progression), `collect_effects` covers progressive items (Progressive Glove → Power Glove → Titans Mitts) and FRLG's implied HM items, and fill restrictions are exported (`allowed_items` / `forbidden_items` per location, `item_locations` per item for prizes and dungeon items).

**Generator:** places prizes and dungeon items first, inside their allowed spots. 25/25 seeds verified by AP; a deliberately broken seed is caught.

**ROMs:** built from the Japanese v1.0 ROM + a static patch + placement writes. Every byte outside the text and credits matches AP's ROM (14/14 seeds), and every message that depends on placement (pedestal, tablets, bomb shop, Sahasrahla, King Zora, bottle merchant) says the same as AP's. AP's random flavour-text picks are fixed instead.

**Preset `alttp/open`:** AP defaults (open, no glitches, Ganon, 7/7 crystals, dungeon items in their dungeons, key drops on, vanilla entrances) with Misery Mire/Turtle Rock medallions fixed to Ether/Quake and hints off. The exporter refuses map shuffle, standard mode, entrance shuffle, shops, pot shuffle and hints until the patcher handles them.

## 16. Cross-game item randomization (Dec 2026)

**Model:** a run is an AP-style multiworld where each game is one "slot". In-game text names slots by short names: FireRed, ALttP. One fill covers every game's locations, so any item can land in any game.

**Generator:** `Logic::from_games` merges the games' logic under one root region and needs every game's goal. Accessibility is still checked per game. Spoiler placements record the location's game, the item's game, the AP item id, and whether that copy is progression. A FireRed + ALttP seed: about 500 locations, around 180 of them holding the other game's items, generated in about 50 ms. AP's own multiworld (one player per game) verified 15/15 two-game seeds. A deliberately broken seed (Moon Pearl moved into Ganon's Tower) was caught, and the break also left FireRed unbeatable, because some FireRed items were stuck behind it.

**ROMs:** each game's ROM shows other games' items the way AP does for other players:
- FireRed uses its "AP item" and a player-name table. **Byte-identical to AP's 2-player ROM** (12/12 seeds).
- ALttP shows a power star and stores which player the item is for. Text naming another game's item ("Hookshot for FireRed!") is encoded at generation time by a Rust port of AP's text encoder, tested against AP's own output.
- ALttP matches AP's 2-player ROM everywhere outside the text and credits (12/12 seeds). The text and credits match exactly, apart from AP's random choice of which bow the silver-arrow hint names.

**Handing items over while playing:** see section 17.

## 17. Play session: checks and item delivery (Dec 2026)

**Built** (`app/crates/session`). While a run is open, the emulator thread asks the session to look at every loaded game 4 times a second, including the paused one. Each game module has an adapter that only reads and writes RAM, copying AP's own client for that game:
- **FireRed:**
  - checks are the event flags in save block 1 (location id = flag number)
  - the goal is the champion flag
  - items go in one at a time through `gArchipelagoReceivedItem`
  - everything is read only while the player is in the overworld
- **ALttP:**
  - checks are the room, overworld, NPC and misc bits in the save data, plus the live flags of the room Link is in
  - the goal is the game-end byte
  - items go into the WRAM receive queue (item plus sender)
  - everything is read only while the game is in an "in game" mode

**Rules:**
- A check in one game that holds another game's item puts that item in the other game's inbox.
- Inboxes are delivered in order.
- Each game keeps its own "received so far" count in its save, so loading an older save or state just re-sends what's missing. That counts as a repeat, so it gets no second message or log entry.
- `events.jsonl` is the record (`check`, `received`, `goal`, `complete`). Reopening a run replays it, so every inbox comes back exactly as it was.

**UI:** a message feed over the game ("Found HM03 Surf for FireRed", "Got Progressive Sword from FireRed", goals, "Run complete"). The game buttons show how many items are waiting for that game and a ✓ once its goal is done; hovering shows checked/total.

**Tested** with the real cores and no UI (`cargo run -p session --example sim`):
- A faked ALttP check sent HM03 Surf to FireRed, and FireRed showed "received one HM03!".
- A faked FireRed check sent a Progressive Sword to ALttP, which took it (sword level 1).
- Reloading an old FireRed state re-sent Surf with no repeat message.
- Reopening the session from the log rebuilt the same state.
- Setting both goals completed the run.

**Not done:** ALttP's "scout" requests (the ROM asking what's at a location before you get it; AP uses them for a few spots).

## 18. Cross-game door shuffle (Dec 2026)

**Decided:**
- Doors only: games change only through doors, with no Tab switching and no save states.
- Every building and dungeon door goes in one shared pool, coupled and type-matched.
- New run picks the starting game, or Random.

**How a door works at play time (no door changes in the ROMs).** Each frame, the session watches the game being played for the moment a door transition starts:
- **FireRed** writes where the warp goes (`sWarpDestination`, 0x02032060; not in AP's symbols, found by watching RAM) about 35 frames before the new map loads.
- **ALttP** closes the spotlight (mode 0F), then loads the underworld (06) or overworld (08). We act on the first frame of the load. Entering is identified by the entrance id ($010E); leaving is identified by the room id ($A0), and the game looks up the matching exit itself.

If the door leads somewhere in the same game, the pending transition is just pointed there. If it leads into the other game, this game freezes on that frame and the other game is pointed at the target door. The other game is always frozen mid-door too, from when you last left it, so the arrival is the same kind of edit.

**First visit** (revised Dec 2026: every door goes where it says, every time). When a door run starts, every game except the starting one is prepared in the background. The app plays its opening with scripted presses up to its first door (FireRed: new game, then the bedroom stairs; ALttP: file select, then out of Link's house) and freezes it there, mid-door. Preparing takes about 0.4 s for ALttP and 0.9 s for FireRed. FireRed's player name is written into its save block as the run's player name. So the first trip into a game is a normal door arrival, and a game's start room is only reachable the normal way, the same as the logic says. If a scripted opening ever fails, the old behaviour is the fallback: the game starts fresh and its first door goes where you were heading.

**Suspend/resume.** The frozen-mid-door state survives app restarts. Each game's emulator state goes to `games/<id>/suspend.state` and the session's view to `session.json`. They're written on every door into another game, every 2 minutes, and on closing the run or the app, and restored when the run is reopened. These aren't save states for you; those stay off.

**Door data** (`doors.json`, from `tools/export_doors.py`):
- **FireRed:** 182 doors (145 buildings including Pokémon Centers, gyms and marts; 37 dungeons). The player's house is left out.
- **ALttP:** 47 doors (18 dungeons, 29 multi-door caves). Left out:
  - Link's house, Sanctuary and the Old Man (save & quit spots)
  - Ganon's and Agahnim's towers
  - single-door houses and caves: they send you back out using a saved copy of where you came in. Possible later.
- Every door was checked in the real games: FireRed 364/364 sides with `fdoors`, ALttP 47/47 with `zdoors`.

**Generator** (`generator::doors`):
- The layout is built step by step: it always extends from a door end you can already reach, prefers links that open somewhere new, and never closes the last open end. Then items are filled into it.
- Logic: only the starting game's start is reachable from the root. Another game's start region (ALttP's save & quit, FireRed's menus) becomes reachable once you're anywhere in it. FireRed's "Start Game → Pallet Town" only counts when FireRed is the starting game.
- About 230 doors, roughly 70 of them leading into the other game, in about 0.1–0.5 s.
- `check_door_seed.py` (independent of the Rust code) passed 10/10 seeds. Two deliberately broken seeds (doors into one game cut off; Moon Pearl moved into Ganon's Tower) were caught.

**Tested end to end** with both real cores (`doorsim`, `doorsim2`):
- **Start in FireRed:** a FireRed door into ALttP boots ALttP fresh, and Link's first exit from his house lands inside the linked ALttP door. Walking out of it brings you back to FireRed, in front of the door you took.
- **Start in ALttP:** going through a door into FireRed boots FireRed fresh, and the bedroom stairs drop you outside the linked FireRed door. Without a Pokémon, as expected; that's still open.

**Tested** (`prepsim`, both directions): the other game is prepared, a door from the starting game arrives straight away, everything is suspended and rebuilt from disk, and walking back out lands in front of the original door.

**Open:** what to do about arriving in FireRed with no Pokémon; ALttP single-door houses and caves; ALttP's name comes from the scripted file select (whatever mashing typed).

## 19. Openings played by the app; FireRed starts with a Pokémon (Dec 2026)

**Decided:**
- The FireRed preset turns on AP's **Skip Intro**. Oak's speech asks boy/girl, the names and the starter, and you begin in Pallet Town with your Pokémon; no lab sequence. This changes only one option byte in the ROM, and the logic export is the same (checked: the ROM is still byte-identical to AP's).
- New run has FireRed choices: **Player** (Boy/Girl) and **Starter** (Bulbasaur/Squirtle/Charmander/Random). Random is picked from the seed and stored with the run.
- The app plays **every** game's opening when that game has no in-game save yet, in every run:
  - the game you're in: until you have control
  - door runs, the others: to their first door, frozen there (section 18)

**FireRed script:** text is mashed through. The boy/girl and starter menus are spotted on screen by their window frames and answered with Down presses, then A. Afterwards the gender byte and the starter's nickname (its species name) are checked; if a choice didn't take, the console resets and tries again with different timing. Then the run's player name is written into the save and into the starter's original trainer name (otherwise the game would treat it as traded). Takes about 1 s; the tests needed one try.

**Tested** (`prepsim`): girl + Charmander, player name "Spencer", in both starting games. The girl's sprite shows in the overworld; the starter's trainer name matches.

**Not done:** the rival's name (whatever mashing typed); ALttP's file name.

## 20. Fix: bunny Link through cross-world doors (Dec 2026)

**Bug:** a bunny from the Dark World who took a door whose target is in the Light World stayed a bunny inside. ALttP keeps the world you came from when it loads a room. Walking back out didn't help either.

**Fix:** when a door arrival loads the inside of an ALttP door, the session also sets the world to that door's own world (`world` in `doors.json`: overworld area 0x40 or higher is the Dark World), and sets the bunny state the way walking in there normally would: Dark World without the Moon Pearl = bunny, Light World = never. Leaving to the overworld needed nothing; the game already sets the world from the area. This keeps every interior in its vanilla world, which is what the logic assumes.

**Tested** (`examples/bunny.rs`, through the adapter): a Dark World bunny into Eastern Palace arrives as Link and is a bunny again outside in the Dark World. Light World Link into Palace of Darkness without the pearl arrives as a bunny and is Link again back in the Light World.

## 21. Options: controls, controllers, hotkeys, fast forward (Dec 2026)

**Decided:**
- **Controls:** each console (GBA, SNES) has a profile of console button → inputs (keyboard keys, controller buttons, stick directions). A game can override single buttons; lookup goes game, then console, then defaults.
- **Controllers:** each console, and optionally each game, can prefer a controller, remembered by name and model id (plugging order breaks ties between identical ones). If it isn't connected, any controller works and the play screen says so.
- Controllers are read in the backend inside the emulator loop (SDL2 since Dec 14, see §36; gilrs before). Keyboard keys come from the window.
- Input while the window isn't focused: off, with a toggle.
- **Hotkeys are bindable:** fast forward (hold), fast forward (toggle), switch game, debug panel, back. A controller hotkey can be a combo, and its buttons don't reach the game while held. Switching game and fast forward are handled in the backend; debug and back are sent to the window.
- **Fast forward:** 1.5×–16× (default 2×; 1.5× alternates one and two frames per frame), sound muted. Door watching still runs on every emulated frame. Defaults: Space, or RT/ZR on a controller.

**Where:** `settings.json` in the app data folder (`src-tauri/src/input.rs`). The new **Options** tab edits it, saving on every change: click a binding and press the key or button; hold a combination for controller hotkeys.

**Tested:** unit tests for the mapping (defaults, game overrides, no X on GBA, preferred controller, the missing-controller fallback, unfocused window, combos kept from the game).

## 22. Auto-map for door runs (Dec 2026)

Agreed: a visual map (not a text list) of how doors connect, shown as an
overlay while playing (hotkey M, rebindable) and as a full Map view per run in
the Runs tab; it can also be popped out into its own window (second screen).
Shuffled doors only (walking connections aren't tracked); no map in runs
without door shuffle.

- **Rooms** are door "places" from doors.json, exported by
  `tools/export_doors.py`: FireRed uses the map a warp leads to (e.g. "Pewter
  City", "Cerulean City House 2"); ALttP uses its overworld area for outside
  ends and the cave/dungeon/house name for inside ends.
- **Data** comes from the run's `events.jsonl` (every door taken is already
  logged with where it went), so the map works for door runs played before it
  existed. A room shows once you've been in it, listing every shuffled door
  in it; doors you've been through (from either end) show where they lead, the
  rest show "???". The current room is the one you last came into through a
  door.
- **Backend:** `src-tauri/src/map.rs`, commands `run_map`, `run_map_save`,
  `open_map_window`. Status has `run` so the pop-out follows the run being
  played. Room positions (auto laid out, draggable) are saved in
  `runs/<id>/map.json`, so the overlay, Runs view and pop-out agree.
- **Frontend:** `views/MapView.tsx` (SVG; d3-force places only rooms without a
  position, existing ones stay put). Same-game links are solid in the game's
  colour, cross-game links dashed amber. Pan by dragging the background, zoom
  with the wheel, drag rooms by their title, double-click a known door to jump
  to where it goes, "Where am I" re-centres. The pop-out window is the same
  page in a second window labelled "map" (main.tsx checks the label);
  capabilities include it. `open_map_window` must be an async command:
  building a window from a sync command deadlocks on Windows (white window,
  main window frozen).

### 22a. Following the player (not just shuffled doors)

Agreed after first use: the map follows where you actually are.
- **Moves** without a shuffled door are logged as `moved` {game, from, to, how}:
  - `walk`: across to the next area with no transition, e.g. Pallet Town → Route 1, or Kakariko → Eastern Palace grounds.
  - `fixed`: a door that isn't shuffled, stairs, or a hole (Link's House, your house, single-door ALttP caves).
  - `jump`: save & quit, death/whiteout, Fly/Teleport/Dig/Escape Rope, flute, mirror.

  Walks and fixed doors draw a grey line between rooms (dotted = walked). Jumps only move "you are here". Only recorded from this version on.
- **Rooms**: doors.json has a `places` section, written by `export_doors.py`:
  - FRLG: every map → room. Floors of one building/dungeon are merged (B1F, 2F, Roof, Elevator, "Room N", S.S. Anne), so stairs inside don't make rooms.
  - ALttP: overworld areas ($8A) with any door in them get a hand-picked name (ALTTP_AREAS). Doorless fields aren't rooms; walking through them joins the rooms either side.
  - ALttP underworld: the place is worked out on entering. It's the place whose door exits from the current room ($A0) if there is one, else the place behind the entrance that loaded it ($010E). It's kept while moving around inside. Overworld names are chosen not to clash with insides (export warns if they do).
- **Detection** (`Adapter::locate`, `Session::follow`, run every frame in door runs):
  - Ordinary play = FRLG overworld callback / ALttP modules 07, 09, 0B.
  - Hints:
    - FRLG: a new warp destination with a warp id → fixed. Walking across a map connection also sets one, with no warp id, so no-id is not a hint.
    - ALttP: spotlight (0F) or falling in a hole (11) → fixed.
  - Leaving ordinary play without a fixed hint and ending somewhere else = jump. Returning to the same room clears that (battles, menus). Hints are kept up to 180 calm frames, then dropped.
  - Shuffled doors are skipped, since they're logged as doors already.
- **Tested** (`examples/follow.rs`):
  - FRLG: in/out of the player's house = fixed ×2; Pallet → Route 1 = walk.
  - ALttP: out of Link's House = fixed; walk south = walk; death + continue → Link's House = jump.

## 23. FireRed level scaling + trainer level % (Dec 2026)

Agreed:
- AP's "spheres" level scaling, computed across the whole run: ALttP items and cross-game doors count.
- AP's battle-event quirk is kept.
- "Spheres and distance" is left for later; distance means something else with shuffled doors.
- A "Trainer levels %" knob, like AP's Modify Trainer Levels.
- Both are per-run FireRed options in the New Run wizard. Level scaling is on by default; trainer levels default to 100%, range 0–200.

**How AP does it** (worlds/pokemon_frlg/level_scaling.py):
- Hidden "scaling" event locations are added for every trainer group, wild table (land, water, each rod tier) and static Pokémon. Each sits in the region where you meet it.
- Each has a vanilla base level: the lowest in a trainer's party, the highest in a wild table, or the static level.
- All base levels, sorted low to high, are the levels handed out.
- After the fill, AP walks the spheres. Each sphere's scaling locations take the next levels: trainers and encounters from separate lists, in vanilla order within a sphere.
- Battle events (gyms, rival, Giovanni, …) only count after their sphere, so what they open is a later sphere.
- Each Pokémon keeps its spread around the base level:
  - Trainers: `min(new*lvl/old, new+lvl-old)`.
  - Wild slots: `max(...)`.
- Rematches follow their first battle. The E4/Champion rematch never goes below the scaled first fight.
- Trainer level %: every trainer Pokémon's level is multiplied by it, after scaling.

**Ours:**
- `logic.json` is exported with level_scaling on. That only adds the 974 scaling events and the exits to their regions; nothing else changes.
- `scaling.json` comes from `tools/export_frlg_scaling.py`.
- **Generator:** `Settings.scaling` takes `ScalingRequest`s. After the fill it ports AP's sphere walk (`level_spheres`) and writes `spoiler.level_order[game]` = scaling locations, sphere by sphere. Door runs use the rewired logic.
- **romgen:** `frlg_levels.rs` hands out the levels in that order, writing trainer level bytes, wild min/max and static levels, then applies the %. It uses Python's round-half-to-even.
- `Preset::build(.., &Levels)`. A run's FireRed options now also store `level_scaling` and `trainer_levels`.
- **Tested:** byte-identical to AP's ROM, with AP running its own level_scaling over our placements (`verify_roms.py`):
  - FRLG alone at 100% and at 137%.
  - FRLG + ALttP.

  Door runs can't be checked against AP, but they run the same code on the rewired logic. Generation stays around 0.15 s.

**Exp multiplier** (added right after): AP's "Experience Multiplier" game option, 0–1000% in steps of 10. It's a per-run FireRed option in the New Run wizard (stored as `exp_multiplier`). The ROM stores it as a u16 at `gArchipelagoOptions + expMultiplier`; patch.json now has that address as `addresses.<rev>.exp_multiplier`. `Preset::build` writes it when it isn't 100. Checked byte-identical to AP with trainer levels 120% + exp 250% + level scaling.

## 24. Run map: layout, location counts, logic colours, real maps (Dec 2026)

Agreed:
- Rooms don't overlap and names aren't cut off.
- Each room shows a green number (unchecked locations in logic with what you have) and a red one (unchecked, not in logic yet); a ✓ when all are checked.
- Doors you can't get through yet are red.
- Clicking a room opens its real map from the game's PopTracker pack, with pins coloured by **our** logic (not the pack's Lua).
- Packs live in the project's `trackers/` folder (user-provided, never copied).

**Layout:**
- Room width fits its title, count badges and each door row, measured with a canvas, 200–480 px.
- Rooms are pushed apart as rectangles with a 28 px gap, after placing new rooms and after a drop. The dropped room stays put and the others move.
- Positions are saved as before.

**Which room a location is in:** `doors.json` has `places.locations` (item location → room).
- **FireRed:** the map of its AP region (`parent_map`). Player's PC → Player's House.
- **ALttP caves and dungeons:** AP's region graph is walked back to an overworld door. Walk-in doors are preferred to holes. A few "only by a drop" caves have overrides in ALTTP_INSIDE.
- **ALttP overworld items:** AP has one region per world, so the tracker pack's pin position gives the screen. That goes through the big-area table (from the ROM's area size table) to the area.
- Six more areas got names because they have items: Zora's Domain, Haunted Grove, Hyrule Bridge, Catfish's lake, Digging Game, Stumpy's grove.

**What's in logic** (`src-tauri/src/tracking.rs`):
- The run's logic is rebuilt from the presets plus the spoiler's door layout (`Doors::apply` with the same pairing). The `entrances_randomized` flag is set for door runs.
- What you have is precollected items plus every item at a checked location (`check` events), collected with the same classifications as the generator. Events are then swept.
- Each location gets a status: checked / logic / locked. Each exit gets open = region reached and rule met; door ports look up their exit.
- The built logic is cached per run (about 20 ms to build). Status is recomputed only when `events.jsonl` grows.

**Tracker maps** (`tools/export_tracker.py` → `tracker.json`; `src-tauri/src/tracker.rs`; `RoomPanel` in MapView):
- **Pins:** every pin in the pack's `locations/**.json`, matched to AP location ids through `location_mapping.lua`. A location in more than 3 sections only keeps its first (FireRed's PC item is in every PC).
- **Maps per room:**
  - Maps that only have this room's pins are shown whole (FireRed has a map per building; ALttP has one per dungeon).
  - Otherwise the most specific map is cropped to this room's pins, at least 256 px across. Overworld areas get the world map, caves get ALttP's cave-interior collage.
  - Setting variants ("_er", "reduced") are skipped, except ALttP's cave interiors, which only exist as ER maps.
- **Pins:** green = all can be got now, yellow = some, red = none yet, grey = all checked. Click a pin to list its locations. Locations not on any pin are listed below the map.
- **Images:** `tracker_image` returns the PNG bytes as a raw IPC response; the frontend turns them into object URLs and caches them.
- **Coverage:**
  - FireRed: 235/239 locations on a map. Missing: three Route 11/12 items and one in Sevault Canyon, which the pack has no pins for.
  - ALttP: 249/259; only the dungeon "Prize" pseudo-locations are missing.
- **Known oddities from the pack:** ALttP's "Link's House" item and the Old Man are pinned on the Dark World map.

### 24a. Route to a room

The room panel has a **➜ Route here** button. It lists the steps from where you are (the map's current room) to that room, and highlights them on the map in white. The route updates as you move.
- **What it can use:** only what's on the map:
  - Shuffled doors you've been through, both ways, since doors are coupled.
  - Places you walked between, and unshuffled doors.
- **Jumps** (save & quit, Fly, …) aren't routes.
- **Shortest:** fewest transitions (Dijkstra in `findRoute`, MapView.tsx).
- **Closed doors:** a door logic says you can't get through yet costs 1000, so it's only used when there's no other way, and it's shown in red with a note.
- **Known gap:** unshuffled-door and walk links are treated as two-way, so a one-way drop (a hole) could show up in a route backwards.

## 25. Third game: Ocarina of Time via Ship of Harkinian (started Dec 2026)

**Decisions (Dec 10):**
- OoT through Ship of Harkinian (SoH, PC port), with TP (Dusklight) likely next.
- No SoH patch for now. The app talks to SoH through its built-in **Sail** remote (SoH connects as a TCP client to 127.0.0.1:43384; JSON commands and hooks).
- Seeds are given to SoH as a SoH-format spoiler file.
- Checks are detected from the flags Sail forwards, via SoH's check→flag table.
- Items are given with `give_item randomizer <id>`.
- Cross-game doors lead to a placeholder scene, then the app switches games. Coming back uses `entrance <id>`.
- Logic comes from the **Ship apworld** (`oot_soh.apworld`, "Ship of Harkinian", v1.4.1), not AP's emulator OoT world. Its location names match SoH's. (Its location ids are NOT 9.3.2's RandomizerCheck numbers, so everything matches by name.)
- Door pool (later): interiors, grottos and dungeon entrances. Overworld connections stay vanilla.
- First preset uses the apworld's defaults, except options mainline SoH 9.3.2 can't express (see step 2).
- Mainline SoH 9.3.2, not SoH's separate Archipelago build (that one is based on 9.2.3).
- Other games' items appear in OoT as a Green Rupee (`romgen::soh::FOREIGN_ITEM`). A custom model later needs a modded SoH.
- Order: logic → single-game items run → doors.

**Step 1, logic: done.**
- `export_ap_world.py` handles "Ship of Harkinian". All rules are rule_builder, so no tracing is needed.
- **Age split** (`soh_split_ages`): AP sweeps OoT once per age. "is child/adult" means the sweep's age in exit rules. In location rules, AP tries both ages for the location's region.
  - Every region becomes `<name> [child]` and `<name> [adult]`, exits rewired to the same age's copy, with rules simplified for that age. Exits whose rule becomes false are dropped.
  - The plain region holds the locations and is reached from either copy. A location's rule becomes "(child copy and rule as child) or (adult copy and rule as adult)".
  - A new "Start" region leads to both ages' copies of Menu.
  - Time of day is events in this apworld, so it needs nothing special.
- **Custom rules lowered:**
  - `CanAffordSlot` → Progressive Wallet count, from the export seed's shop prices. The SoH seed must use the same prices; with shops unshuffled they're vanilla.
  - `HeartsAtLeast` → combinations of Heart Containers and Pieces of Heart over the starting hearts.
  - `HasBottleCount` → its child rule.
- **Prefill:** only what SoH's pre_fill really places (rewards, songs, keys by shuffle setting), with allowed locations. The vanilla shop "Buy …" items in its pre-fill list are shop events, never placed.
- **Tool fixes found on the way:**
  - `check_logic.py` now collects locked items (SoH locks vanilla songs, ocarinas, and so on).
  - `validate_export.py` no longer double-counts the start inventory on AP's side.
  - `verify_with_ap.py` skips locations the world locked itself.
- **Results:**
  - Validation: 60/60 trials match AP (FRLG 20/20 and ALttP 20/20 still).
  - Single-game OoT seeds: 3/3 verified by AP.
  - FRLG + ALttP + OoT seeds: 2/2 verified by AP.
  - 1324 regions after the split; 268 item locations with default options.

**Step 2, single-game items run: in progress.**

*SoH settings (done).* The apworld was written for SoH's Archipelago build, so a few of its options have no 9.3.2 setting. The preset sets those to vanilla behaviour in `options.json`, so our logic and the game agree:

| apworld option | default | preset | why |
|---|---|---|---|
| kakariko_gate | open | closed | no 9.3.2 setting (the gate opens with Zelda's Letter, as in vanilla) |
| skip_child_zelda | yes | no | no 9.3.2 setting. "HC Zeldas Letter" and "HC Malon Egg" become locked vanilla locations, as SoH has them |
| complete_mask_quest | yes | no | no 9.3.2 setting (only in slot data; logic doesn't use it) |
| skip_scarecrows_song | yes | no | no 9.3.2 setting (only in slot data) |
| ganons_castle_boss_key | lacs_dungeon_rewards | lacs_vanilla | SoH's Light Arrow cutscene is always adult + Shadow + Spirit, which is exactly lacs_vanilla. Our fill puts the boss key there, so SoH's own "Ganon's Boss Key" is set to Anywhere (a plain placement) |

Every other option keeps the apworld default. `soh_overrides.json` maps them to SoH setting names and values; every value was checked against SoH's option lists. Hints are off in SoH, because hint text would have to be in the spoiler.

9.3.2 did fold some of these into other settings (`config/ConfigUpdaters.cpp`): child Zelda skip became "start with Zelda's Letter" + "Skip Waking Talon", and mask quest became "start with every mask". Mapping those is possible later; vanilla is the safe exact match for now.

Re-export: 1327 regions, 270 item locations. Validation 60/60, and 3/3 single-game seeds verified by AP.

*SoH tables (done).* `tools/export_soh_tables.py <soh checkout>` → `modules/oot_soh/soh_tables.json`:
- **items:** English name → RandomizerGet id. Used to check names (SoH silently turns an unknown name into "no item") and for `give_item randomizer <id>`.
- **locations:** full spoiler name → RC id, quest, vanilla item and price, and the collection **check** `{type, scene, flag, params}`. Parsed from every `locationTable[RC_…] = Location::Base/Chest/Collectable/GSToken(…)` in the randomizer sources. Names are built like SoH's (area prefix + short name, or the explicit spoiler name), and defines are evaluated from z64save.h and the enums.
- Matching mirrors SoH's own `GetRandomizerCheckFromFlag` / `…FromSceneFlag` (hook_handlers.cpp):
  - OnFlagSet: INF_TABLE / EVENT_CHK_INF / ITEM_GET_INF / RANDOMIZER_INF by flag; GS_TOKEN by actor params.
  - OnSceneFlagSet: TREASURE → CHEST, COLLECTIBLE → COLLECTABLE, GS_TOKEN → GOLD_SKULLTULA, by scene + flag.
  - Only quest "both"/"vanilla" (no MQ yet).
- All 270 of our locations have a check, with no two sharing a flag.

*Spoiler file (done).* `romgen::soh::Preset` (`soh_base.json` + `soh_tables.json`) writes the SoH spoiler for a run:
- version `Dewey Charlie (9.3.2)` (the only thing SoH validates), seed, file hash, settings, and locations.
- Our placements plus `fixed`: the 172 locations SoH expects but our logic doesn't fill (unshuffled tokens, vanilla shops, carpenters, …). `tools/make_soh_preset.py` takes those from a SoH-generated default spoiler and checks each against the vanilla table.
- Ice Traps get a disguise (model + name) like SoH's own seeds.
- Test: the file has exactly the 442 locations SoH's own default seed has, and every item name exists.
- `soh-spoiler` bin writes one by hand for testing (drag the file onto the SoH window, then make a new randomizer save).

*Sail connection (done, Dec 10).*

- **Server** (`crates/session/src/sail.rs`): listens on 127.0.0.1:43384. SoH is the TCP client and keeps retrying, so the order things start in doesn't matter. Messages are JSON + a 0 byte both ways. Hooks are queued for the adapter; command/effect results are kept by id. SoH runs our messages on its network thread, so we only send `give_item` while a save of this run is in gameplay.
- **Adapter** (`crates/session/src/soh.rs`), the same `Adapter` trait the emulated games use:
  - *Checks:* OnFlagSet / OnSceneFlagSet → `soh_tables.json` flags, matched like SoH's `GetRandomizerCheckFromFlag` (inf flags by flag, GS tokens by actor params, chests/collectibles/GS by scene + flag).
  - *Save files:* SoH's working directory is the run's folder, so `Save/fileN.sav` (JSON) is readable. On OnLoadGame the adapter reads it:
    - `randomizer.inputSeed` must be `er-<run seed>`, or the save is refused ("isn't from this run").
    - Every check flag set in the save counts (catches play while the app was closed).
    - The received count comes from it too.
    - `sohStats.buildVersion` is compared to 9.3.2 (warning only).
  - *Received count:* randomizerInf word 34 (16 flags owned by Master Quest Jabu/Forest pots, which can't exist with MQ off). After each delivery the changed bits are set/unset with Sail's SetFlag/UnsetFlag, which write without firing hooks. They're saved with the game, so loading an older save re-sends the rest, like the emulated games.
  - *Delivery:* `give_item randomizer <RandomizerGet id>`. SoH drops it silently when Link can't take items (jumping, climbing, cutscene…) and still answers "success". So an item counts only when OnItemReceive follows, and is re-sent after 4 s otherwise. If a check was found within 2.5 s before sending, the next arrival is assumed to be that chest's item and skipped.
  - *Goal:* OnTransitionEnd into the Chamber of the Sages (68) straight from Ganon's arena (79), which is the ending.
  - *Status for the UI:* waiting to connect / connected, no file / mid-game (reload your file) / playing file N / file from another seed.
- **Session:** `Adapter::external()` marks games with no emulator memory. `Session::tick_external()` polls them with `NoMemory` (4×/s from the emulator thread, even when no core is loaded). `Session::external_status()` feeds the UI.
- **Library:** GameDef `external: true` (platform "PC", no core). The "ROM" is the path to `soh.exe`, used in place and never copied or deleted. The check needs `soh.o2r` and `oot.o2r`/`oot-mq.o2r` beside it. Test play from the Library just starts SoH in its own folder.
- **Runs:**
  - Creation writes `games/soh/` (`app/src-tauri/src/soh.rs`):
    - `Randomizer/er-seed.json` (romgen) and `Save/`.
    - `shipofharkinian.json`: a copy of the player's own SoH config with Sail on, `gGeneral.SpoilerLog = ./Randomizer/er-seed.json`, and `DontGenerateSpoiler` removed (that setting deletes the seed file).
  - On Windows SoH ignores SHIP_HOME and uses its **working directory** as home (libultraship `GetAppDirectoryPath`). `soh.o2r`/`oot.o2r` are still found next to the exe. So `run_play` starts `soh.exe` with `current_dir = games/soh` (SHIP_HOME set too, for Linux/macOS), once per run. `run_launch_external` starts it again after it's closed.
- **Play view:** external games get a pill (green/yellow/red dot) and a status panel. A run with only external games shows the panel and the item feed instead of the screen. A "Launch Ship of Harkinian" button appears when it isn't connected.
- **Fix (Dec 10):** SoH's FlagType starts with FLAG_NONE = 0. The adapter had every number one low, so live checks never matched, and counter writes went to eventInf (4 words) at word 34, out of bounds in SoH. FlagType is now exported into `soh_tables.json` (`flag_types`) and read from there.
- **Not yet:** OoT in door runs (step 3); MQ dungeons (the counter word would have to move).
- **Tests:**
  - Sail framing with a fake client.
  - The adapter end to end with a fake SoH over a real socket: save read, live check, chest-guarded delivery, counter flags, foreign save, goal.
  - Run folder config merge.

## 26. Ship of Harkinian inside the app: the Metro build (Dec 10)

**Decisions:**
- **Option 4: our own SoH build**, drawing inside the app's window. Chosen over positioning or suspending a separate window, so door runs feel seamless, and because the custom item model will need a modded SoH anyway.
- **Metro build only.** Stock SoH is no longer accepted: the Library check needs `metro.txt` next to `soh.exe`.
- **Built by GitHub Actions** on the fork `spencer2585/Shipwright-Metro`, branch `errando`, starting from the `9.3.2` tag. Workflow `metro-build`; the artifact is `soh-metro-windows`.
- **Messages** ("Found X for FireRed") show through SoH's own notifications while it's on screen.

**The fork (`metro/README.md`):**
- **Embedding:** `metro/libultraship.patch`, applied to the submodule by the workflow (the repo's rules say not to edit submodules in-tree). In `gfx_dxgi.cpp`, when `METRO_PARENT_HWND` holds a window handle:
  - The game window (class `N64GAME`) is created `WS_CHILD | WS_VISIBLE` inside it, sized to the parent's client area.
  - Fullscreen toggling is off.
  - A click gives it keyboard focus.
  - Focus and background input are already tracked per window, so nothing else changes.
- **`soh/soh/Enhancements/Metro/`** adds console commands, which Sail can send. They run on SoH's network thread, so they only record what to do; the per-frame hook (`OnGameFrameUpdate`, which runs even while frozen) applies it on the game thread.
  - `metro_pause 1|0`: sets `gPlayState->frameAdvCtx.enabled`. That's frame advance with no stepping: gameplay stops, but rendering and window messages keep going. Window messages must keep flowing because a child window shares input handling with ours, so a stalled SoH would stall the app. Sound is muted through `AudioSettings_GetMasterVolume` (the one SoH-layer edit). Suspending the process was rejected for that same shared-input reason.
  - `metro_notify <text>`: `Notification::Emit`, queued for the game thread.

**The app:**
- `run_play` starts SoH with `METRO_PARENT_HWND` set to the main window (`embed::parent_handle`).
- `embed.rs` (Windows: `FindWindowExW(parent, "N64GAME")`, `SetWindowPos`, `SetFocus`) places, shows and hides the child window.
- **Play view:** external games get clickable pills. While SoH is shown, the stage has an `.embed-area` whose rect × devicePixelRatio is sent with `embed_place` on resize and every status poll. SoH's window first appears covering the whole app until it's placed. `embed_place(null)` hides it when another game is shown or the view closes.
- **Emulator thread:**
  - `Cmd::ShowExternal(id)` sets `active = None` (the emulator waits), and `Session::show_external` freezes every external game except the shown one.
  - Switching to an emulated game freezes SoH again.
  - A run with only external games shows SoH from the start.
  - New notices are forwarded with `notify_external` while SoH is on screen.
- **Adapter:** `set_paused` sends `metro_pause` and re-sends it whenever SoH reconnects (`pause_sent`). `notify` sends `metro_notify`.
- SoH processes are killed when the app exits, since their window lives inside ours.
- **Not compile-checked from the cloud:** the Windows-only parts of `embed.rs`, because the Rust Windows target couldn't be downloaded there. The SoH fork is checked by its Actions build.

## 27. OoT in door runs (started Dec 10)

**Decisions (with Spencer):**
- **Age carries over.** You come back into OoT at the age you left it. The generator tracks this exactly (below).
- **Pool:** interiors, special interiors and grottos/graves are `building`; the 11 dungeons plus Ganon's Castle are `dungeon`. Thieves' Hideout and the overworld stay vanilla.
- **Mechanics:**
  - OoT-to-OoT doors use SoH's own entrance overrides, written into the seed file.
  - Cross-game doors are caught by the Metro mod in `Entrance_OverrideNextIndex` (the one function every shuffled transition goes through). It cancels the transition, freezes, and sends a Sail hook. Arrival is `metro_warp <entrance>`.
- **First arrival with no OoT file yet:** SoH waits at file select. Once the run's file is loaded, the app warps you to the door you came through.

**doors.json (done):** `tools/export_soh_doors.py` reads SoH 9.3.2's `entranceShuffleTable`, region names and entrance numbers (grottos are 0x700/0x800 + offset).
- **89 doors:** 11 dungeons, Ganon's Castle, 35 interiors, 5 special interiors, 37 grottos/graves.
- **Format:** `aged: true`. Names are age-less, and the generator adds ` [child]`/` [adult]`. `ages` says which ages have each side's exit in our logic. `soh.outside` / `soh.inside` are the entrance numbers to enter and to leave.
- **Region names:** the apworld (SoH 9.2.x) names some 9.3.2 regions differently, mostly overworld spots 9.3.2 split off (Link's Porch, DMC Temple Exit, ZR Atop Ladder, …). The `RENAMES` table maps them, the potion shop is Front/Back by side, and Deku Theater comes out in Lost Woods.

**Generator (done), `doors.rs`:**
- **`split_by_age`:** when any door is aged, every region of the other games gets an ` @adult` copy. The original means "here, having left OoT as a child", the copy "…as an adult". Exits stay within their copy. Locations move to `<region> @any age`, which both copies reach. `Rule::Region` accepts either copy.
- **Door ends are resolved per age:** OoT uses its `[child]`/`[adult]` regions; other games use the original or the copy. Linking points each age's exit at the same age's landing, so the age passes through any chain of doors.
- **Visiting a game** (being anywhere a door lands in it) leads to its start in the matching copy. For OoT that's `Start`, which the apworld already gates (adult needs "Time Travel", AP's own model of save-warping and the Master Sword).
- **`Doors::fits`:** two OoT doors link only if the same ages can use their outside (child-only Deku Tree / Jabu, adult-only Forest/Fire/Water/…, both). Without this, most layouts made Ganon's Castle child-only and none were beatable. Other games' doors fit any OoT door.
- **Full accessibility stays on.** Some layouts strand a child-only spot (e.g. grotto butterfly fairies, which need sticks) behind an outside only an adult reaches in practice. They're rejected and retried within the existing 50-layout budget.
- **Results:** OoT-only door seeds take ~0.1 s; FireRed + OoT 0.5–0.9 s; all three games 0.7–0.8 s. 20/20 OoT-only and 20/20 three-game door seeds generated. Test `crates/generator/tests/oot_doors.rs`: the vanilla pairing is beatable; OoT-to-OoT links respect ages.
- **Not verified externally:** AP can't check door runs, so the age model rests on construction plus these tests.

**Seed file (done):**
- `romgen::soh::DoorWiring` (OoT doors.json + the run's OoT-to-OoT links) writes SoH's `entrances` list. That's one override per shuffled direction, in the shape of SoH's `CreateEntranceOverrides`: a's way in → `{index: a.in, destination: a.out, override: b.in, overrideDestination: b.out}` and b's way out → a's way out. Types are SoH's EntranceType numbers.
- Door runs set "Shuffle Entrances" On, "Dungeon Entrances" On + Ganon, "Interior Entrances" All and "Grottos Entrances" On. Without those, SoH's grotto code ignores overrides, and save warps and similar don't follow shuffled doors. The changes they make (adult may enter the Deku Tree, shooting gallery men leave for the wrong age, …) are permissive or already match our logic.
- Doors leading to other games get no override; the Metro build stops there.

**Metro build (pushed):**
- `Metro_OnEntrance(original entrance)` is called from `Entrance_OverrideNextIndex`, `Entrance_OverrideDynamicExit` and grotto exits (0x800 + grotto id). If the entrance is in the `metro_doors` list, it sends the Sail hook `{"type": "MetroDoor", "entrance"}` and freezes. The vanilla transition still finishes behind the other game, and freezing only happens between transitions.
- `metro_warp <entrance>`: on the game thread, once no transition is running, it resumes and starts a fade-black transition to that entrance. Grotto numbers go through `Grotto_OverrideSpecialEntrance`, so grotto return data is set.

**App (done):**
- **Adapter:**
  - `door_names` comes from doors.json.
  - `set_foreign_ends`: the session tells it which ends lead to other games, and it sends `metro_doors` on every connect.
  - `transition()` yields `MetroDoor` hooks.
  - `redirect(end)` queues `metro_warp`: the way in for `Outside`, the way out for `Inside`. It's sent once a save of the run is playing, so on first arrival SoH waits at file select with "Load or start this run's file…".
- **Session:** `arrive` hands external games their arrival directly (they queue it).
- **Emulator thread:**
  - A door into SoH puts it on screen (`show_external` + `arrive`, emulators wait).
  - While SoH is shown, `watch("soh")` runs every loop, and a door out switches to the target emulator and freezes SoH.
  - A door run whose current game is SoH starts with SoH on screen.
  - The Play view moves keyboard focus with the screen (`embed_focus`).
- **Tests:** the fake-SoH door test covers `metro_doors` on connect, `MetroDoor` → transition, and a queued warp sent after load; plus the seed file's override pairs.
- **Not yet:** see section 28 (map and stopping, done Dec 11).

## 28. OoT: stopping, resuming and the run map (Dec 11)

Spencer reported three problems: OoT rooms missing from the run map; stopping in OoT and loading again starts at Link's House / the Temple of Time; stopping in another game without closing SoH doesn't reconnect. Decisions: keep SoH running (hidden, frozen) when play stops, saving first; turn on SoH's Remember Save Location; map rooms for OoT.

**Why Link's House / ToT:** SoH loads at its save-warp spawn. That's in logic (AP's Root Exits → Child/Adult Spawn), but a jarring place to land. And the app closed SoH without saving.

**Metro build:**
- `metro_save`: on the game thread, with autosave's rules. It waits for SoH's save thread, then answers `MetroSaved {ok}`.
- `metro_status`: answers `MetroStatus {loaded, fileNum, seed, counter, sceneNum, entrance}`. `counter` is randomizerInf word 34, from memory, so it's newer than the save file.
- `Metro_OnEntrance(entrance, target)`: `target` is where SoH's entrance shuffle sends Link. Every non-foreign entrance sends `MetroEntrance {entrance, target}`, and every arrival sends `MetroArrived {sceneNum, entrance}`.
- **Bug fixed:** grotto loads (`Grotto_OverrideActorEntrance`) never called `Metro_OnEntrance`, so a grotto leading to another game didn't stop there. They now do (0x700 + grotto).

**App:**
- **Stop (Unload) and window close:** `Session::save_external` sends `metro_save` and waits up to 3 s. Close runs on `CloseRequested`, while SoH's child window still exists. SoH stays running after Unload. The app exit still kills it.
- **Run config:** `gEnhancements.RememberSaveLocation` = 1, also patched into older runs' configs at launch (`soh::update_config`). SoH still uses the spawn for grottos and fairy fountains, and the entrance for dungeons.
- **Reconnect:** the adapter sends `metro_status` on every connect. A loaded save of this run is Ours and ready right away, with the in-memory counter; flags come from the save file plus live hooks.
- **Session:** external games start in `Mode::Playing`. In `Fresh`, the first door after resuming in OoT was swallowed (treated as a boot transition) and SoH stayed frozen.
- **Map:**
  - `export_soh_doors.py` now writes rooms:
    - Overworld areas and dungeons are one room per scene (`SCENE_ROOMS`; day/night and boss rooms merged).
    - An interior, grotto or grave is its door's inside region.
  - It also writes `places.locations` (269/270), `places.scenes` (scene → room where a scene is one room) and `places.jump_entrances` (warp pads, blue warps).
  - The adapter's `locate` picks the room in this order:
    - the transition's target (grottos share a scene and a generic entrance)
    - the arrival entrance, if it's a door's
    - the scene
  - Hints: Fixed for loading zones; Jump for warps, loads and status.
- **OoT-to-OoT doors:** `MetroEntrance` for a door entrance is queued and returned by `transition()`, so the session logs a `door` event and the map links it. The session's `redirect` that follows is skipped, because SoH already did it. The skip flag is cleared on the next pump.
- **Tests:** reconnect via status and save round trip (`picks_up_after_reconnecting_and_saves`); OoT-to-OoT door logged without a warp; rooms from arrivals.

## 29. Game modules: manifests, formats, the module check (Dec 11)

Background work before adding many games (the planned list is every mainline Zelda and Pokémon, the 3D Marios and the Mario RPGs). Decided with Spencer: options declared in the manifest; older runs warn, they don't refuse.

**Manifest:** `modules/<folder>/game.json`, read by the new `crates/modules`:
- `id`, `name`, `colors`, `data_version`.
- `runs`: `{kind: "core", platform, core, ram_base}` or `{kind: "external", platform, runner, requires}`.
- `rom`: extensions, known dumps (sha1/md5, label, rando_ready, note), header checks as data (offset + ASCII + label).
- `art`: libretro thumbnail system and titles.
- `code`: `adapter` (session) and `builder` (romgen, via `runs.rs`).
- `presets`: id, name, `slot_name`.
- `options` + `options_note`: each option has `affects` (rom / opening) and a `type`: choice (with optional `random`), number (min/max/step/unit), bool.

**What changed in the app:**
- `games.rs` builds the catalog from manifests at startup (a broken module is skipped with a message). It's sorted by id.
- `runs.rs`: presets, preset folders, slot names and options all come from manifests. `Manifest::resolve_options` fills defaults, clamps numbers to their step, and picks "random" choices from the seed (a hash of seed + option id, so FireRed's random starter for a given seed differs from before). ROM builders and runners are matched by the manifest's names.
- SoH's install check moved to `soh::check_install` (runner "soh").
- Session `adapter_for` matches `GameSetup.adapter`.
- The new-run form draws each game's options from its manifest (`OptionRow`); FireRed's hand-written form is gone.

**Formats:** every data file carries `"format"`, and `modules::read_data` refuses a newer one than this build reads (`modules::formats`: game 1, logic 2, doors 1, tracker 1, patch 1). The map, tracking, tracker and session readers use it; the generator and romgen already checked theirs.

**Older runs:** `run.json` records each game's `data_version`. Listing a run adds notes when it differs ("Made with … data version 1 (now 2)…") or when a game is gone, shown on the run card. Runs from before this have no version and get no note.

**Module check** (`src-tauri/src/module_check.rs`, part of `cargo test`, about 1 s):
- every manifest names an adapter, builder and runner this app has (`session::ADAPTERS`, `runs::BUILDERS`, `runs::RUNNERS`)
- every preset generates 3 seeds on its own
- with doors.json: vanilla doors beatable, 3 shuffled-door seeds, every location has a room (or is in `places.unplaced`, OoT's Link's Pocket), every room key is a real location
- tracker.json: rooms exist, pins' maps and locations are real
- all games together, with and without doors

Adding a game is in tools/README.md ("Modules").

**Next, per the plan:** Emerald (game 4), then release prep for friends, then the external runner/link refactor (Dolphin first). Settled for that refactor: embed by reparenting with a positioned-window fallback; pause by suspending the process; sleep in three levels (frozen → trimmed working set → closed with a save state over a memory budget).

## 30. Ship of Harkinian: settings, saves and setup (Dec 11)

Agreed with Spencer: settings carry over to new runs only (a run may want its own), with a prompt; the save is made and loaded automatically like FireRed and ALttP; setup is easy for anyone, with a dev override.

**Settings** (`soh.rs`):
- The app keeps the player's SoH settings at `<data>/soh/settings.json`; before the first save there, the SoH install's own config is used.
- `user_settings` strips what the app sets per run: `Window` (except the graphics/audio backends), `gRemote`, `gRandoSettings`, `gOpenWindows`, the seed file and drag-drop keys in `gGeneral`, `RememberSaveLocation` and `BootSequence`. Empty groups are pruned.
- New runs: `write_home` starts from those settings, then adds the run's own.
- When play stops: if the run's settings differ from the defaults (and from what was kept for this run only), the play screen asks "Use for new runs too" or "This run only". "This run only" is remembered in the run's `metro-run-settings.json` until they change again.

**Auto save** (Metro 2, `MetroBoot.cpp`): runs boot to the file select (`gSettings.BootSequence` = 2). With `METRO_AUTOPLAY=1`, once the file select has loaded the seed, the mod opens file 1. On first launch it makes file 1 like name entry's "End" would (`Sram_InitSave` with the randomizer quest), named from `METRO_PLAYER_NAME` (NTSC letters only; other regions keep "Link"). If file 1 isn't a randomizer file, the mod leaves it to the player.

**Setup:**
- OoT's `game.json` `runs` has `min_version` (2) and `release` (`spencer2585/Shipwright-Metro`, tag `metro-v2`, asset `soh-metro-windows.zip`).
- The setup wizard offers "Set it up for me" or "Use my own install" (the default in dev builds).
- Automatic: downloads the release asset into `<data>/soh-metro/<tag>/`. Own install: uses the picked `soh.exe` where it is.
- Both then make the game data if missing: the Metro 2 extract-only mode (`METRO_EXTRACT_ONLY=1 soh.exe <rom>`) shows SoH's progress window and quits with 0/2/3.
- `check_install` requires metro.txt version ≥ `min_version`.
- **To ship:** make release `metro-v2` on the fork with the Actions artifact zip as `soh-metro-windows.zip`. A later app that needs a newer mod bumps `min_version` and the tag.

**Tracker fixes:**
- Locked (vanilla) items only count once their location is checked; before, Saria's ocarina put Song from Malon in logic.
- Aged exits also have a plain-name entry, open if either age can use the exit; before, the map showed every OoT door as open.

## 31. Game 4: Pokémon Emerald (Dec 12)

**Decided:** AP's default locations; works like FireRed everywhere (one shared Gen 3 system, not a second one); FireRed's options carried over (level scaling, trainer level %, exp %); goal is Champion only for now (the others come with per-game options); a player of one Pokémon game never needs the other set up. The app plays the whole opening.

**Shared Gen 3 code** (FireRed's, generalised; the data says what differs):
- `romgen::gen3` (was `frlg`): patch.json now says how the "found X's ITEM" tables are laid out (`name_tables`: entry size, player/name limits, whether own items/name are listed). FireRed's defaults are unchanged; still byte-identical to AP.
- `session::gen3` (was `frlg`): the overworld check can be a callback value (Emerald) or a byte (FireRed); `item_id_offset` for Emerald's BASE_OFFSET.
- Manifests name `gen3` for adapter and builder; `frlg` is still accepted.
- **Two games on one core:** both run on mGBA. A core DLL has globals, so a second game on the same core loads its own copy of the core file (temp folder, `retro_host::instance_path`). Without this FireRed + Emerald would have shared one emulator.

**Logic:** AP's Emerald world exports with our tool; one new rule type, `CanReachEntrance`, is written out at export as "reach its region + its rule" (stays right when doors move). 40/40 AP comparisons match.

**ROMs:** `tools/export_emerald_patch.py` → patch.json + tokens, built by the same Rust builder. Byte-identical to AP's ROM, alone and with FireRed + ALttP (3/3 seeds, `verify_emerald_rom.py`); FireRed re-checked after the refactor.

**Level scaling** (AP's Emerald has none; ours works like FireRed's): `tools/export_emerald_scaling.py` adds the scaling events to logic.json and writes scaling.json in FireRed's format.
- Trainers: one per trainer battle in AP's region data (the rival's six versions as one); rematches follow.
- Wild: one per species per table (land, water, each rod with its rod rule) in AP's encounter regions; levels read from the ROM.
- Legendaries: at their encounter events.
- Battle events: the 8 gyms, Champion, Maxie (Space Center), Shelly, Steven.
- 1283 scaling locations; the ROM changes only level bytes.

**Opening** (`session::emerald_opening`): AP keeps the vanilla start, so the app plays all of it: Birch's speech (boy/girl from the menu on screen; the name is written afterwards), truck, clock, Mom, the rival's house, Route 101, the bag (starter picked on screen), the battle, Birch's lab.
- Decided from the game's state (map, position, story flags), not timing. Overworld text is cleared with B; YES/NO boxes get YES; naming screens are left empty (an empty nickname = the species name).
- Ends in the lab with the starter (player takes over), or walks out of the lab door for door runs (`opening_at_first_door`: earlier warps don't count as the first door).
- About 10,000 frames, ~4 s in the background. Every gender × starter passed first try.

**Doors** (`export_doors.py`, 160: 133 buildings, 27 dungeons): AP has no entrance shuffle for Emerald, so a door is a two-way warp from a town/city/route into an indoor map or cave (map type read from the ROM header). Left out: the player's and rival's houses and Birch's lab, Trick House, Mirage Tower, secret bases, Battle Frontier, event islands, and anything unreachable in this preset. `sWarpDestination` = 0x02032568 (found by watching RAM). All 320 sides land in the real game (`gen3doors`).

**Tested end to end** (`gen3sim`, two mGBA instances): FireRed + Emerald door run starting in FireRed; Emerald's opening plays to the lab door and freezes; a FireRed door into Emerald arrives inside the linked Emerald building; walking out returns outside the FireRed door. 8/8 three-game door seeds pass `check_door_seed.py`.

**Pokémon doors play their animation first (Dec 12):** a Gen 3 door into another game used to switch the moment the game picked the warp, so coming back finished the old door animation before jumping to the new spot. Now the game keeps running until the door has faded to black (or it starts loading the next map, before it reads the destination), then freezes and switches (`Adapter::door_faded`; at most 2 s). Coming back just loads the arrival spot and fades in. The same applies to the first door when a game is prepared. ALttP and OoT are unchanged (they already switch at the right moment).

**OoT doors too (Metro 3, Dec 12):** a door into another game used to let SoH finish the vanilla transition (hidden) and freeze in the door's own destination, so coming back showed that place before the warp. Now Metro lets the fade-out play, then holds the game on the black screen before the next scene loads, and only then sends `MetroDoor` (so the app switches after the animation, like the Pokémon games). `metro_warp` while held just changes which scene that load goes to, so OoT fades in where Link arrives. Transitions that aren't fades (rare) fall back to the old way. No app change; Metro 2 still works the old way.

## 32. Teleports to spawn rooms (Dec 12)

**Why:** a door can lead somewhere you can't get back out of with what you have. OoT's logic assumes save warp (the Desert Colossus via the Great Fairy fountain). Fixing that in logic wouldn't stop it happening in practice. So teleports are a safety valve, and **logic never counts on them**. Logic is monotonic, so a way back to the start adds nothing anyway.

**Rules:**
- Each game lists its spawn rooms in game.json `spawns`:
  - FireRed / Emerald: the player's house (Emerald by gender: `when`)
  - OoT: Link's house, Temple of Time
  - ALttP: Link's house, Sanctuary
- A spawn room unlocks the first time you're in it (`spawn` event). The start game's first spawn room is unlocked at the start of the run.
- From the run map (⤴ Teleport, or "Teleport here" on a spawn room) you can go to any unlocked one, in any game, at any time.
- It happens once the game being played is in ordinary play: not in a menu, battle, textbox, cutscene or door. Asking again replaces it, and it can be cancelled.
- Door runs only.

**Session** (`request_teleport`, `start_teleport`, `try_jump`):
- Within the game being played: it warps there.
- Into another game: this game freezes where it is (new mode `Idle`) and the session switches. The other game then warps:
  - Frozen on a door: that warp is under way, so it's pointed at the spawn instead (like a door arrival).
  - Left in ordinary play: it starts a warp.
- A door arrival into an `Idle` game also has to start a warp (nothing is under way). That goes through the same path as `{"door", "side"}`.
- Pending warps are kept in the suspend info.
- Teleports are logged (`teleport` event): the map moves "you are here", and replay knows which game you're in.

**Per game** (`Adapter::teleport_ready` / `teleport`):
- **Gen 3:**
  - Ready = in the overworld with the global script context shut down (status byte 2, 8 bytes before the context).
  - The warp is the game's own `warp` script command: `39 group num warpId -1 -1`, then `end`. It's written into the unused top of the script context's call stack, and the context is set to run it.
  - Script context addresses aren't in AP's symbols. They were found by scanning IWRAM for the command table pointer pair: Emerald 0x03000E40, FireRed 0x03000EB0 (FireRed v1.1 has every RAM symbol at the same address as v1.0).
  - Mid-door it rewrites sWarpDestination instead.
  - Works while walking; surfing/biking are reset by the game itself on arrival.
- **ALttP:**
  - Ready = module 07/09/0B, submodule 0, Link standing or a bunny.
  - Teleport = load the entrance's inside (entrance 1 Link's house, 2 Sanctuary) in the Light World, the same as a door's way in.
  - From ordinary play the screen must be forced blank with HDMA off first (a door's spotlight leaves it like that). Otherwise the room's graphics come out garbled.
- **OoT:** `metro_warp` with the entrance (626 Link's house, 83 Temple of Time). Metro already handles both ordinary play and the black screen of a held door. Ready = a save of the run is playing and Link isn't mid-arrival.

**Tested:**
- `tele3`: Gen 3 from ordinary play, standing and walking, in both games.
- `ztele`: ALttP house ↔ Sanctuary, overworld → house, into a dungeon by its door from inside, dungeon → Sanctuary, out of a door from inside.
- `telesim`: a FireRed + Emerald door run, real cores. It covers:
  - locked/unlocked
  - a teleport within FireRed
  - Emerald → FireRed with FireRed frozen on a door
  - a FireRed door into Emerald left `Idle`
- SoH unit test: `metro_warp` and the landing room.

**Fixes after the first teleport playtest (Dec 12):**
- **Emerald/FireRed: wrong building after a door.** Some warps fade to white, not black (e.g. into the Sky Pillar). `door_faded` only knew black, so the game wasn't frozen until the next map had started loading. By then the game had already read the destination, so the arrival landed at the door's own vanilla destination. Two changes:
  - A white fade now counts too (it's caught 7 frames before the load).
  - If a door arrival comes after the destination was read anyway, the game lands there and is then warped on to where it should be (`Gen3::late`, through the same warp script as teleports). The map doesn't see the in-between stop.
  - Our own script warps also no longer look like a door being taken.
  - `fadeprobe` checks both the in-time and the late case.
- **OoT: Link in the void after a grotto arrival (Metro 4).** Leaving the Treasure Chest Game left a positive `respawnFlag`. The next scene (the Kakariko Redead Grotto) then took Link's room and position from that respawn point, not from the grotto's entrance. `metro_warp` now clears the flag before warping. Grotto returns still set their own.

## 33. Gen 3 door hold: the game waits at a door (Dec 12)

**Why:** for Pokémon, the app used to guess from outside when to freeze a game going through a door into another game: the screen faded, or the next map started loading. The guess has to land in the few frames before the game reads its warp destination, and every new kind of fade can break it (the white Sky Pillar fade did). OoT already works the other way: Metro holds the game itself on the black screen and waits. Now Pokémon does too.

**Hook** (`romgen::gen3_hold`, installed by `Preset::build_for_play`; `build` stays what AP would make, for the byte-for-byte checks):
- Every warp ends in `WarpIntoMap()` (it reads sWarpDestination) and then the main callback `CB2_LoadMap`. Every pointer to `CB2_LoadMap` in the ROM now points to a small routine at 0x08FFFF10, in the unused last 256 bytes. The header "ERHOLD", version 1, and the gate address sit just before it.
- Not armed: it runs `CB2_LoadMap`, nothing changes. Fly, whiteout, the player's own doors and teleports all go through like that.
- Armed (gate byte 0 = 1): each frame it sets "waiting" (byte 1) and returns, staying on the faded screen, until "go" (byte 2). Then:
  1. It applies the destination again: location = sWarpDestination.
  2. It calls `LoadCurrentMapData()`. On Emerald it keeps `sLastMapSectionId` for the map name popup; FireRed's version doesn't set one.
  3. It calls `SetPlayerCoordsFromWarp()`, clears the gate, and carries on with `CB2_LoadMap`.
- The gate is at 0x0203FFF8, past the end of what both games and AP use. AP's own variables end at 0x0203D7EA (Emerald) and 0x0203FD1E (FireRed).
- The addresses aren't hardcoded. They're found in the ROM being built, by the shape of `WarpIntoMap` (push; three calls; pop) whose first call loads gLastUsedWarp, gSaveBlock1Ptr and sWarpDestination. So FireRed 1.1 and LeafGreen work without having been seen.
  - `CB2_LoadMap`: the callback set right after `WarpIntoMap`.
  - Found: Emerald 0x0808556C / CB2_LoadMap 0x08086964; FireRed 1.0 0x080567F4 / 0x08058004.

**Session (`session::gen3`):**
- `door_faded` arms the gate and waits for "waiting".
- `redirect` / a mid-door teleport write sWarpDestination and set "go". It doesn't matter whether the game is already waiting or not yet: it reads the new destination either way, so freezing late can't send you to the wrong place any more.
- A hold nobody asked for (left armed) is let go at once.
- ROMs without the header (runs made before this) keep the old way: fade detection plus the `late` fallback.

**Tested:**
- `holdprobe`: Emerald via the white Sky Pillar fade, FireRed via a black fade. Each holds for 2 s, then lands where it was pointed. The next unarmed warp is ordinary.
- `gen3doors` with `HOLD=1`: every door end through the hold, Emerald 320/320 and FireRed 364/364. Without `HOLD`, Emerald 320/320, so ordinary warps are untouched.
- `telesim`, `gen3sim` on hold ROMs: all pass. The gate reads armed and waiting while FireRed is frozen on the door.

## 34. Metro 5: looking less like malware to Defender (Dec 12)

Defender flagged the Metro 2 build (`Behavior:Win32/DefenseEvasion.A!ml`, a machine-learning verdict) and holds new builds for a cloud check before they run. No code change is guaranteed to stop that; signing is the lasting fix. Two cheap, honest changes:
- **Its own identity.** The program is now `soh-metro.exe`, and its file details say Ship of Harkinian Metro (a fork by spencer2585). Before, it was an unsigned soh.exe carrying the official build's name and details, which looks like a tampered copy.
  - The app takes either name.
  - A saved path to soh.exe runs soh-metro.exe if one is next to it (a newer build copied over an older one).
- **It hides its own window.** The app used to show and hide SoH's window from outside (another program hiding a window is an evasion pattern). Metro 5 handles `WM_APP + 0x4E` (1 show, 0 hide) itself. The app still moves the window.
  - For older builds the app does it the old way; the exe name tells it which.

The app now logs `external_started` in the run's events when it starts SoH. Together with SoH's own log, that shows how long Windows held the program before it began.

## 35. Metro 6: SoH on the right GPU (Dec 13)

**The cause of the slow and hanging OoT starts.** SoH's crash dump said `Ship::HResultException: HRESULT failure: 0x887A0005`, which is DXGI_ERROR_DEVICE_REMOVED: the graphics device was taken away. Defender's performance recording showed AMD GPU error logs written while SoH hung, on a PC whose graphics card is an RTX 3070. The AMD part is the CPU's integrated GPU. Windows had run SoH there, as it may for a program it doesn't know; Metro is a new exe every build. Defender itself spent almost no time on SoH.

**Fix (Metro 6, libultraship patch):**
- The DX11 device is made on the adapter `IDXGIFactory6::EnumAdapterByGpuPreference(HIGH_PERFORMANCE)` returns (`gMetroAdapter`). If that fails it falls back to Windows' choice.
- soh-metro.exe also exports `NvOptimusEnablement` / `AmdPowerXpressRequestHighPerformance`, the drivers' own "use the graphics card" hints.

## 36. Controllers through SDL2 (Dec 14)

A friend's controllers showed up in Options but no button ever read as pressed (Xbox,
PS5 with and without DS4Windows), and a Switch controller was hard to get detected.
gilrs's Windows backend is Windows.Gaming.Input, which only gives readings to the app
it thinks has focus. In a Tauri app, focus is in WebView2's window, which belongs to
another process, so Windows can decide Metro isn't focused: connected, but every button
up. (Reported to gilrs too: connection events, no button or axis events.)

Now `pads.rs` reads controllers with SDL2's game controller API, like SoH and most
emulators: built from source and linked into the program (`sdl2` crate, `bundled` +
`static-link`). SDL reads input whatever has focus (`SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS`);
the app still decides whether input counts (window focus or the background input option).
It knows Xbox, PlayStation and Switch Pro controllers directly and many more from its
mapping database. Buttons are by position (`SDL_GAMECONTROLLER_USE_BUTTON_LABELS=0`), so a
Switch controller's right face button is East like on every other controller.

SDL's names are turned into the names the settings already used (gilrs's: South, East,
LeftTrigger2, LeftStickY up-positive ...), so saved controls keep working. Triggers give an
axis (LeftZ/RightZ) and, past a third, a button (LeftTrigger2/RightTrigger2). A controller's
uuid is now SDL's GUID, so a preferred controller saved before this falls back to matching
by name (and the names SDL gives can differ: pick it again in Options).

If SDL can't start, Options says why instead of just showing no controllers.

## 37. Doors the game blocks that AP's logic leaves open (Dec 14)

AP only gives rules to the way to a check. A building with nothing in it can sit behind
something the game puts in the way, and AP leaves its door "always open". With door
shuffle that door leads somewhere, so the logic (and the map) said it was usable too early.

Reported: Emerald's Tunneler's Rest House (Route 116). Wanda's boyfriend stands on the tile
in front of it until the Devon Goods are recovered in Rusturf Tunnel (which needs Roxanne
beaten). `export_ap_world.py` now adds a rule to both directions of such doors
(`EMERALD_BLOCKED_DOORS`; arriving from inside puts you on the same blocked tile), and the
current logic.json has the same change.

To look for others, every warp in the pokeemerald and pokefirered decomps was checked for
an NPC standing next to it. Apart from this one, each was either a door AP already gates
(Oceanic Museum, Sootopolis Gym, Magma Hideout, FireRed's Dotted Hole), not a shuffled door,
or someone who moves once you talk to them or battle them (Wally at Mauville Gym, the rival
at Lilycove Department Store, Victor Winstrate, Captain Stern's cutscene). Blockers further
from a door (on the path to it) aren't covered by that check.

## 38. OoT's overworld, warp songs and owls in the door pool (Dec 14)

Feedback: once you reach Hyrule Field, OoT takes the run over. Its overworld is one hub
that leads almost everywhere, so most of OoT's doors are a walk away and runs pile up there.

**Decided (with Spencer):**
- OoT's two-way overworld transitions join the cross-game pool, mixed with buildings. A run
  option, on by default ("Overworld"). Leaving Kakariko toward Hyrule Field can lead into a
  Pokémon Center, and that Pokémon Center's way out comes back to Kakariko's gate. Dungeons
  stay their own pool.
- Warp songs and owls are options, off by default: "Where they always go", "Somewhere in
  OoT" or "Somewhere in any game".
- Spawns aren't shuffled.
- Options that only matter in door runs are marked `doors_only` in game.json; the new-run
  form hides them when doors are off.

**Export** (`export_soh_doors.py`): SoH's entrance table's `Overworld` pairs become doors of
type `overworld` (26; named "Area → Area" since several lead into one area). Where SoH split
an area in two (LW Bridge From Forest / LW Bridge), the way back is taken from the other
part. A few 9.3.2 region names map to the apworld's (`RENAMES`: the crater's Darunia and
summit exits, HF to Lake Hylia). Gerudo Valley's river (one-way) stays vanilla.
`WarpSong` and `OwlDrop` entries become `oneways` (exit, region, ages, SoH entrance).

**Generator** (`doors.rs`): `DoorOptions` per game (overworld; warp songs and owls: none,
`Scope::Game` or `Scope::All`). `pool()` puts overworld with building for pairing (`fits`,
`shuffle`). One-ways are picked first in `connect`: each gets a door end of the
building/overworld pool (its game, or any game), where it can land at every age it's taken
at, no two at the same place (SoH's own rule). Where they land doesn't depend on the pairing,
so the layout search counts on them. Spoiler: `oneways` (from, to door, side: "outside" =
inside that door, "inside" = its way out). Layout attempts went from 50 to 100: OoT alone
with its overworld mixed in gets a beatable layout about one time in ten (it was similar
before); with other games most layouts work.

**SoH** (`romgen::soh`): OoT-to-OoT links of overworld doors use SoH's Overworld type (22);
one-ways that stay in OoT become overrides (WarpSong 3, OwlDrop 1). "Overworld Entrances",
"Warp Songs" and "Owl Drops" are switched on to match the options, which turns on SoH's own
handling (dismounting Epona, grotto returns after a warp, owls going through the override).
One-ways into another game aren't overridden: warp songs and owls go through
`Entrance_OverrideNextIndex`, so the Metro build's door hold stops them like a door.

**Session:** the SoH adapter lists one-ways after the doors (one side: taking them).
`oneway_links` sends one to its door end in any game; the event log marks it `oneway`, and
the run map shows it as a jump (no link). The map, tracking and the logic only use the doors
a run shuffled (from its spoiler), so older runs and runs with the option off are unchanged.

**Untested in the game:** a warp song or owl going into another game, and walking through an
overworld transition into another game (including on Epona), need checking in Metro's SoH
build on a real PC.

## 39. Controllers: SDL's joystick thread, the controller database, unknown devices (Dec 14)

Spencer's controllers (Mayflash Magic NS with SNES pads, a Mayflash GameCube adapter and a
generic Switch controller, adapters in PC mode) mostly didn't show up in Options; the
GameCube one appeared after a while, and stopped when the other was unplugged.

**Cause (from SDL's source, `SDL_windowsjoystick.c`):** on Windows, SDL finds controllers
being plugged in, and reads raw-input ones, through messages to a hidden window. Unless
`SDL_JOYSTICK_THREAD` is on, those messages are only delivered by the app's own window loop
(SDL's video subsystem). Metro uses SDL with no window of its own, so they never were:
controllers present at start were found once, and nothing after that (no hot-plugging; raw
input never updating).

First fix tried: `SDL_JOYSTICK_THREAD=1` (SDL runs its own thread with a message loop). With
it, starting a game failed with "emulator didn't answer": the emulation thread, which also
ran SDL, stopped answering (most likely stuck inside SDL waiting on its joystick thread).
Now SDL has a thread of its own (`pads::spawn`, "controllers"): it starts SDL, delivers the
Windows messages of the hidden windows SDL made on it (`PeekMessage`/`DispatchMessage`, what
an SDL app's window loop would do), reads every controller about 250 times a second, and
leaves the latest reading where the emulation thread picks it up. Nothing SDL does can hold
up emulation any more. (The sdl2 crate lets only one thread per process start SDL.)

Also:
- The SDL community controller database (`src-tauri/gamecontrollerdb.txt`, ~870 Windows
  mappings, zlib) is built in and loaded at start: adapters and clones SDL doesn't know
  itself (Mayflash's included) get a layout.
- Devices with no layout at all are read anyway, as raw `ButtonN`, `AxisN` and
  `HatN{Up,Down,Left,Right}`, so they can be bound in Options. Axes are measured from where
  they rest when the device is found (a trigger resting at one end reads 0 until pressed).

**Untested on a real PC** (the build machines have no controllers): plugging in and out
while Metro runs, and each of Spencer's adapters.

**Still not seeing the SNES pads (Magic NS); the GameCube adapter shows up late.** Likely
SDL's HIDAPI drivers: SDL speaks to Switch, PlayStation and some other controllers directly
over HID, and a device it claims that way is skipped by the ordinary Windows paths. An
adapter that pretends to be a Switch Pro controller but doesn't answer the handshake
properly can be dropped altogether, and the handshake's timeouts would hold up finding the
other devices. Not confirmed, so two things were added to find out:
- Options → Controllers → **Controller mode** (`controller_mode`; SDL restarts on the
  controller thread when it changes): Standard; Compatibility (`SDL_JOYSTICK_HIDAPI=0`, so
  everything goes through XInput, DirectInput or raw input with the database's layouts);
  Without DirectInput (also `SDL_DIRECTINPUT_ENABLED=0`: generic controllers through SDL's
  Windows.Gaming.Input driver).
- **Controller details**: every device SDL lists (name, GUID, known layout or not), any
  that wouldn't open, and any time SDL kept the thread busy over half a second ("Slow").

Result (Spencer, Compatibility): nothing for 1–2 minutes, then both the GameCube adapter
and the SNES pads; in Standard the SNES pads never came. So HIDAPI was dropping the Magic NS,
and something takes a minute or two before generic devices appear in both modes. SDL's own
source notes that DirectInput's setup and search "can take a minute even with no
controllers" in some environments; SDL's Windows.Gaming.Input driver also asks DirectInput
about every controller it sees. Hence the third mode, to test without DirectInput (WGI only
gives input to the app it thinks has focus, the old gilrs problem, so that needs checking
too), and the "Slow" lines, to see where the time goes.

**Crash (Dec 15):** Spencer switched to Compatibility; after a while the GameCube adapter
appeared, then Metro crashed. Not caught yet (a crash inside SDL's C code leaves no Rust
error). Suspects and changes:
- Switching modes restarted SDL inside the running app (quit, then start again on the same
  thread). Starting SDL's joystick drivers a second time in one process isn't something to
  count on on Windows, so the mode now applies at startup only (Options says to restart).
- SDL's Windows.Gaming.Input driver is now only on in "Without DirectInput" mode: it calls
  into DirectInput for each controller it sees and has had crash fixes in later SDL versions.
- `GameController::mapping()` made SDL allocate a new string on every read (250 a second,
  never freed by the sdl2 crate): a leak. GUIDs are now read once when a device opens, without
  the sdl2 crate's panicking `Joystick::guid()`.
- Panics on any thread now go to `errors.log` in the data folder, and CI uploads the build's
  `.pdb` ("metro-symbols") so a crash offset from Windows' Event Viewer can be looked up.

**Compatibility mode result (after the startup-only change):** everything listed within
2 seconds (4 GameCube ports, 2 "MAGIC-S PRO" ports: Spencer's SNES adapter, a Switch Pro
clone, d620:a710), all with known layouts, no crash. But the SNES ports weren't in the
controller list. Their layout comes from the database, which was loaded after SDL started:
SDL had already listed them as plain joysticks, and our handler skipped joysticks that
(by then) had a layout, waiting for a controller announcement that never came. Fixes:
- The database goes in through `SDL_GAMECONTROLLERCONFIG` before SDL starts (Windows lines
  only), so devices get their layout as they're found.
- Devices are also opened by going through SDL's list four times a second, not only on
  its announcements; gone ones are dropped.
- The details show how many layouts SDL knows and whether each device is being read.


## 40. Game 5: Super Metroid (Dec 16)

**Decided with Spencer:**
- Every transition can be shuffled: doors you shoot open, elevators, the lot.
- The room logic comes from **sm-json-data** (what Map Rando uses, CC BY 4.0), not AP:
  AP's Super Metroid world (VARIA) only has logic between areas (about 16 area connections
  plus 4 boss doors).
- Skill preset **Casual**.
- AP still gives the ROM and the 100 item locations.

**ROM** (`romgen::sm`, `tools/export_sm_patch.py`):
- AP's ROM for the preset (VARIA's patches + AP's multiworld basepatch) is saved as a
  static patch against the JU ROM. The preset turns AP's layout patches off and keeps
  vanilla gravity, so the rooms are vanilla, which is what sm-json-data describes.
- The Rust builder rewrites what depends on the run:
  - the item table (8 bytes per location: whose item, which item, sender, progression)
  - other games' item names (the "found X for Y" box)
  - the player tables
  - each location's item PLM (only visibility matters)
  - the Morph Ball eye check
  - the credits spoiler
  - the checksum
- **Byte-identical to AP's ROM** for SM-only placements (3/3, the item pool from the
  export). The credits spoiler orders other games' items by our spoiler, not AP's
  location order (cosmetic).

**Logic** (`tools/export_sm_logic.py`; skill in the preset's `skill.json`):
- **Regions:**
  - one per (room, node, obstacles cleared since entering)
  - door nodes also get "(enter)" and "(exit)"
  - the transition is an exit from one room's "(exit)" to the next room's "(enter)"
- **Strats** are edges. Left out (stricter, never wrong):
  - strats that depend on how you entered or will leave (anything but `comeInNormally` /
    `leaveNormally`)
  - shinecharge carrying, flash/blue suit, G-mode, R-mode
  - room resets
  - "item not collected yet"
- **Requirements** become AND/OR of items, flags and counts:
  - **Techs and notables:** only the ones Casual enables. That's Map Rando's Implicit and
    Basic techs (wall jumps, mid-air morph, frozen enemies, simple shinesparks from a full
    33-tile run), no heat runs, and understanding when Zebes wakes up.
  - **Ammo:** each type is summed per strat, then turned into packs of 5. Ways needing
    more than 10 Missile, 6 Super or 4 Power Bomb packs are dropped.
  - **Damage** (enemies, spikes, heat, lava, acid, ...): summed per strat and per suit
    (none, Varia, Gravity, both), then doubled. It becomes "suit and enough Energy +
    Reserve Tanks", at most 10 tanks. Heat with no suit isn't allowed in Casual.
  - **Enemy kills:** each valid weapon's shots, from enemy HP and damage multipliers.
    Bosses add the preset's boss energy.
  - **Door locks:** colours, gray doors and boss doors are rules on the "(exit)" step.
- **Events:** game flags (bosses, Maridia tube, Zebes awake, ...).
- **Goal:** Mother Brain. Once she's dead, doors are vanilla again for the escape (the
  adapter stops redirecting).
- **Ceres:** left out (AP's ROM starts at the Landing Site).
- **"Missile (green Maridia shinespark)":** vanilla only gets it with a run in from the
  next room. It stays a vanilla missile pack, out of logic (`out_of_logic`).
- **Shinesparks:** in Casual after all. Vanilla needs simple ones for 5 items (Climb
  supers, the two Aqueduct items, the Wrecked Ship reserve, ...).
- **Pool:** AP's, but only as many Missile/Super/PB packs and tanks as any rule counts are
  progression (10/6/4 packs, 10 Energy Tanks). The rest is filler, like AP. With
  everything progression, the fill failed often (SM's start has one reachable item).
- **Results:**
  - Size: 3455 regions, 6657 exits, 99 locations.
  - Full pool: everything is reachable.
  - Fill: 30/30 seeds generated, usually in 1–3 attempts.
  - Against AP: AP's VARIA logic agreed on 9 of the first 12 seeds. The 3 it refused are
    places where sm-json-data allows something VARIA doesn't, e.g. Bomb Torizo through
    Parlor's Alcatraz with just Morph and Missiles, which is the vanilla route.

**Doors** (`doors.json`: 258 doors):
- **Pool:**
  - 229 horizontal, 23 vertical, 6 elevators
  - "outside" = the side that exits right or down
  - Tourian, the sand pits (one-way) and the Main Street morph tunnel stay vanilla
- **Pairing:** within SM, doors pair within their kind, so directions always match. An SM
  door can pair with any other game's door (`Doors::fits`).
- **Generator changes** for SM's one-way rooms (the greedy layout used to close off near
  the end):
  - it tries other open ends before giving up
  - while there are plenty of open ends, it links dead ends first (precomputed fan-out)
  - if it still gets stuck, it finishes with a bipartite matching and repairs by swapping
    pairs of links until every location and goal is reachable
- **Sweep:** now uses a worklist (same fixed point, about 8× faster on SM's big graph).
- **Timing:**
  - SM alone: 1.5–3.5 s per door seed
  - SM + ALttP: 11/12 seeds; one took 10 s of repairs
  - SM + ALttP + FireRed: about 1–2.5 s
- `check_door_seed.py` passes on all of them.

**Play** (`session::sm`, from AP's SNI client + RAM watching):
- **Checks:** the game's own collected-item bits ($7E:D870). AP's location ids are those
  bit numbers (checked against every PLM in the ROM).
- **Items:** AP's receive queue in cartridge RAM ($70:2000, write count $70:2602). The
  ROM's own count is in the save data ($7E:D8AE). snes9x gives no memory map, so
  retro-host now maps its save RAM at $70:0000 itself.
- **Goal:** the time bomb event ($0E), or the ending.
- **Doors:**
  - The first frame of game state $09 says which door: $078D holds the door header.
  - The header is only read when the next room loads (transition step $E2F7, after the
    fade-out). Writing another header there sends Samus through that door. Same game:
    right away. Into another game: SM freezes at that step (`door_faded`).
  - Arriving from a door of another direction (only across games): her position on the
    screen is moved to where that door expects (X low byte 236 right / 19 left, Y 210
    down / 32 up). Without it she landed off-screen.
  - An elevator header works from any door: she rides it down.
- **Opening:**
  - Title, file A, new game. AP's ROM skips Ceres.
  - To the first door: walk left off the ship, shooting, into the Parlor door.
- **Run map:** rooms from `places.rooms` ($079B → room). Doors that aren't shuffled count
  as "fixed".

**Tested with real cores:**
- `smdoor`: redirecting doors, positions, elevators.
- `smsim`, SM + ALttP:
  - The Landing Site door leads into ALttP, and Link walks back in to land at the Landing
    Site door.
  - On another seed, it leads to the Morph Ball Room (same game).
- `smprep`: SM's opening frozen at its first door.
- `smrecv`: items through the queue (Bombs, Missiles).

**Teleports (added the same day):**
- Setting game state $09 alone doesn't start a transition: the game drops back to
  play. It also needs the transition step $099C = $E17D ("hit a door"), what a real
  door hit has on its first frame. With both, plus a door header in $078D and Samus'
  position set for that door's direction, a transition starts from anywhere and
  arrives like a real door. Checked for right, left, down and up headers and an
  elevator: she lands where the vanilla door puts her.
- `teleport_ready`: playing (state $08), not in the escape. The adapter ignores the
  state-$09 frame it caused itself, so it isn't taken for a door.
- Spawn: the Landing Site, as an arrival through its bottom-left door (game.json
  `spawns`; targets can name a door instead of its index).
- `smtele`, SM + ALttP:
  - SM mid-room → ALttP's Link's House.
  - ALttP → SM's Landing Site, with SM sitting idle mid-room.
  - Within SM, after a door into the Morph Ball Room → Landing Site.
  - All arrive and play on.

**Round trips (added the same day):**
- The worry (Spencer's): vanilla logic counts a place as reached even if the way back
  out needs something you only get there (the Morph Ball gets you out of its room).
  Counting such a place as "in logic" before you can leave it is how you get stuck.
- Rule: a Super Metroid place only counts if, with what you have, you can also get
  back to where the run started. Spencer: "back to where it started is fine".
  - "Where it started": the root and where it leads, or anywhere in a game without
    round trips (in a multi-game run, getting out of SM into ALttP is enough).
  - **Pocket credit:** a place you can't get back from still counts if what you'd pick
    up there (and around it) gets you back. Without this the vanilla start (Blue
    Brinstar needs Morph and Missiles to climb out) can never be in logic.
  - An item's or event's own spot ("(item)", "(fXXX)" regions, `"stay": true`) is fine
    if where you reach it from is. With OoT in a door run the age split adds an
    "@any age" spot after it, so this follows chains of them.
  - Beating Mother Brain leads back to the ship (the escape is vanilla).
- Where: `state::sweep` does a forward pass, a backward pass to the homes, then the
  pockets, and repeats until nothing new is picked up. `state::returnable` is the
  cheap version (no pockets) for the door layout search. `locations_in_logic` adds
  pocket credit for locations whose items aren't taken yet (spheres, the run map).
- Fill: `spots_for` counts the item being placed in the pocket check. SM's
  `early_items` (Morph Ball, a Missile) go in right after dungeon prefill, each where
  it can be reached with only the early items: AP-style early items. If that's
  impossible they go in with the rest. `assumed_fill` also has AP's swap: up to 40
  swaps, 12 tries each.
- Doors: the greedy layout uses plain forward reach. Then links are swapped until every
  place is reachable and returnable with every item, and (round trips on) at least 4
  places are reachable and returnable with only the early items. A layout whose fill
  fails 10 times is dropped.
- Option: on for item runs always (no teleport home there). Door runs: game.json option
  `round_trip`, default on. Off sets `games[i].round_trip = false` in the run's logic
  (runs.rs, and the run map in tracking.rs). `er-gen --no-round-trip` for testing.
- Checked:
  - Item-only SM seeds 1–6: 0 stuck locations by an independent checker. Before: 11–15.
  - `check_door_seed.py` does round trips too (`--no-round-trip` to turn it off). SM
    door seeds with it on: PASS. A seed made with it off: FAIL under round trips
    (2/99), PASS without, so the checker does tell them apart.
- Generation time: SM door seeds about 3–50 s. SM + ALttP + FRLG door seeds 10 s to
  2 min (about 20 s with round trips off); most of it is fill attempts on layouts
  that don't work out (ALttP dungeon keys). All five games with doors: about 20 s.
- `check_door_seed.py` still can't read OoT's age-split doors, so the five-game seed
  isn't checked independently.

**Not done:**
- **Tracker pack:** Spencer doesn't have one yet.
- **Elevators** taken in play (only arriving through one is tested).
- **Other skill presets.**
- **More spawn rooms** (save rooms, for example).

## 41. Games made in Metro Studio (Dec 17)

Metro Studio (its own app, `D:\ER randomizer Project\studio`, local for now) is a
logic builder: areas, rooms with zones, locations, events, entrances, items,
settings with overrides, helpers, start and goal, room pictures with pins. People
can hand Spencer a finished Studio game; the game's integration (adapter, ROM or
mod, opening) is still written in Metro. Super Mario Galaxy is the first game to
be built in it.

**Shared crate (`crates/studio`).** The Studio game format (`project`) and the
converter (`convert`) live in Metro's repo; Studio depends on it (and on
`generator`) by path, so both apps read and convert a game the same way. The
converter turns a Studio game, for one set of setting values and a seed, into
Metro's logic.json (format 2) and doors.json (format 1):
- regions = zones (`area/room/zone`) plus "Start" → the start spawn's zone
- connections and entrances' vanilla connections = exits (`door:area/room/entrance`)
- locations keep their Studio numbers as ids; events are event locations whose
  item is `@area/room/event`; helpers are written out; setting tests decided
- items: every item's copies, then the leftover locations drawn from the fill
  pool (trap percentage of them traps), picked with the seed
- doors.json: one door per pair of normal entrances, `free` (see below); fixed
  and one-way entrances stay where they go in the game (one-ways not shuffled yet)

**In Metro.** A module whose game.json has `"studio": "<folder>"` (relative to the
module) is a Studio game: `Manifest::load` adds its Studio settings as options
(affects rom; plus "Trap percentage" when the pool has traps), and
`Manifest::logic_files(preset_dir, options, seed)` makes its logic and doors for a
run (runs.rs, tracking.rs, the module check). Same options and seed, same files, so
the run map rebuilds the same logic. The module still needs a preset (for its
slot name) and its code (adapter, builder). Studio games have no run-map rooms yet
(map.rs skips a game without doors.json).

**Free doors (decided with Spencer).** Studio entrances have no kinds and no set
way in: a door pairs with any door, and both directions always match (walk through
A, arrive at B; walk back through B, arrive at A). So a house door can lead out of
another building's front door. Metro's shuffle is directional (an outside end links
to an inside end), so a free door gets a random direction per layout
(`Doors::random_flips` / `flipped`), which makes any side pair with any side across
layouts, including with other games' doors. The spoiler's `flipped_doors` lists
them (tracking applies them when rebuilding the layout; a Studio game's adapter
will need them too). Non-free doors consume no randomness, so existing games' seeds
are unchanged. Super Metroid's door kinds stay as they are (Samus's momentum needs
them); if a Studio game ever needs kinds, an optional group can be added later.

**Studio's Check tab** uses the same converter and Metro's generator: one settings
combination in detail, or a fuzzer (random settings and seeds, failures grouped),
as item runs or door runs.

Tested: `module_check::a_studio_game_plays_with_others` (crates/studio/tests/tiny,
a three-room game, as a module, alone and with ALttP, both settings, item and door
runs, flips seen).
