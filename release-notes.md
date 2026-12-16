Alpha 0.1.1 of Metro, a multi-game randomizer with cross-game entrance randomization.

**Games:** Pokémon FireRed, Pokémon Emerald, A Link to the Past, and Ocarina of Time (through [Ship of Harkinian Metro Alpha 0.1.0](https://github.com/spencer2585/Shipwright-Metro/releases/tag/alpha-0.1.0), which the app downloads for you).

**New**
- Ocarina of Time: new door-run options. **Overworld** (on by default): the exits between OoT's areas join the door pool, so leaving an area can lead into a building in any game. **Warp songs** and **Owls** (off by default): where they always go, somewhere in OoT, or somewhere in any game.
- The spoiler lists where warp songs and owls lead.

**Controllers**
- Controllers are read with SDL, like most emulators: Xbox, PlayStation and Switch controllers work directly, with the SDL community database for adapters and clones. Input works whatever window has focus.
- Controllers are found as they're plugged in and out.
- Options → Controllers has a controller mode (Standard, Compatibility for adapters and clones, Without DirectInput for PCs where controllers take minutes to show up) and a details list of every device found. If you'd picked a preferred controller before, pick it again.

**Fixes**
- Emerald: Tunneler's Rest House (Route 116) is no longer in logic before the Devon Goods are recovered (Wanda's boyfriend stands in front of it).

**Install:** download `Metro_0.1.1_x64-setup.exe` and run it (Windows 10/11, 64-bit); it installs over 0.1.0 and keeps your games, saves and runs. It isn't code-signed, so SmartScreen may warn you: **More info** → **Run anyway**.

You need your own ROMs. The [README](https://github.com/spencer2585/metro-randomizer#games) lists which ones.

This is an alpha: expect bugs, and please report what you hit.
