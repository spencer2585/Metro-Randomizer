# Metro

A multi-game randomizer with cross-game entrance randomization. Items are shuffled across
several games, and doors can lead from one game into another: walk into a house in
Pokémon FireRed and come out in Hyrule. Every game runs inside the one app, with a map
of the doors you've found and a tracker.

It's inspired by [Archipelago](https://archipelago.gg), and its game logic comes from
Archipelago's worlds, but it doesn't use Archipelago itself. It's a standalone app:
generating a run is quick, and there's no server to set up.

**This is an alpha.** Expect bugs. Back up anything you care about.

## Games

| Game | Runs in | ROM you need |
|---|---|---|
| Pokémon FireRed | mGBA (built in) | FireRed (USA/Europe) v1.0 |
| Pokémon Emerald | mGBA (built in) | Emerald (USA/Europe) |
| The Legend of Zelda: A Link to the Past | Snes9x (built in) | the **Japanese** v1.0 ROM (Kamigami no Triforce) |
| Ocarina of Time | [Ship of Harkinian, Metro build](https://github.com/spencer2585/Shipwright-Metro) | an OoT ROM Ship of Harkinian supports |

No ROMs are included. You need your own copies of the games. The app checks each ROM
you give it and tells you if it isn't one it can use. The emulator cores and the Metro
build of Ship of Harkinian are downloaded the first time you set a game up.

## Install

Windows 10 or 11 (64-bit) only for now.

1. Download `Metro_<version>_x64-setup.exe` from
   [Releases](https://github.com/spencer2585/metro-randomizer/releases).
2. Run it. It installs for your user only, so it doesn't need admin rights.
3. The installer isn't code-signed, so Windows SmartScreen may warn you. Click
   **More info**, then **Run anyway**.

Then open Metro and set your games up in the **Library** tab: drop each ROM onto its card.

## Map images

The run map shows each room's real map, taken from the games'
[PopTracker](https://github.com/black-sliver/PopTracker) packs. The images for A Link to the
Past, Emerald and Ocarina of Time come with Metro. FireRed's don't yet: to get them, put the
Pokémon FireRed/LeafGreen Tracker pack by Vyneras (v4.1.3, unzipped, in a folder named
`pokemon-frlg-tracker`) in the `trackers` folder next to `Metro.exe`.
Without it, FireRed's map still works, just without the pictures.

## Your data

Everything Metro stores (your ROM copies, saves, runs, settings) is in
`%APPDATA%\dev.errando.app`. Uninstalling the app doesn't remove that folder.

## Building from source

You need Rust (stable), Node.js 20 or later, and on Windows the Visual Studio C++ build
tools.

```
npm install
npm run tauri dev      # run it
npm run tauri build    # make the installer
```

`cargo test --workspace` runs the tests. [`DESIGN.md`](DESIGN.md) explains how every part
works. `tools/` has the Python scripts that export game logic from Archipelago's worlds
(see [`tools/README.md`](tools/README.md)). The app itself never runs Python.

## License

Metro's own code is under the [MIT License](LICENSE). Some data in `modules/` comes from
other projects. [`THIRD_PARTY.md`](THIRD_PARTY.md) lists where it comes from and under
what license.
