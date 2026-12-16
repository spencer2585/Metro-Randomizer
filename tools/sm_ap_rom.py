"""
Build the ROM AP itself would produce for a Super Metroid placement (helper for the
other SM tools; also runnable on its own).

    python sm_ap_rom.py options.json sm_ju.sfc spoiler.json out.sfc

The multiworld has one AP player per game in the spoiler (slot names = our game ids),
like verify_with_ap.py; only the SM player's ROM is built.
"""

import json
import sys
import tempfile
from pathlib import Path

SM = "Super Metroid"


def build_multiworld(sm_options: dict, placements, games=("sm",), other_options=None, seed: int = 1):
    """placements: (location, location_game, item, item_game, progression) tuples."""
    from BaseClasses import ItemClassification
    from test.general import setup_multiworld
    from worlds.AutoWorld import AutoWorldRegister
    from worlds import AutoWorld

    ap_names = {"sm": SM}
    if other_options:
        ap_names.update({g: n for g, (n, _) in other_options.items()})
    types = [AutoWorldRegister.world_types[ap_names[g]] for g in games]
    opts = [sm_options if g == "sm" else other_options[g][1] for g in games]
    # Each world gets the random state of player 1 of a one-game seed 1 (what presets were exported with).
    states = {g: setup_multiworld(AutoWorldRegister.world_types[ap_names[g]], (), seed=seed,
                                  options=opts[i]).worlds[1].random.getstate() for i, g in enumerate(games)}
    mw = setup_multiworld(types, (), seed=seed, options=opts)
    for i, g in enumerate(games):
        mw.worlds[i + 1].random.setstate(states[g])
    for step in ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances", "generate_basic"):
        AutoWorld.call_all(mw, step)
    pl = {g: i + 1 for i, g in enumerate(games)}
    for g, p in pl.items():
        mw.player_name[p] = g
    mw.sprite = {p: None for p in pl.values()}
    mw.sprite_pool = {p: [] for p in pl.values()}
    for loc, loc_game, item_name, item_game, prog in placements:
        location = mw.get_location(loc, pl[loc_game])
        if location.item is not None:  # SM's bosses are locked events
            continue
        item = mw.worlds[pl[item_game]].create_item(item_name)
        if prog:
            item.classification |= ItemClassification.progression
        else:
            item.classification &= ~ItemClassification.progression
        location.place_locked_item(item)
    return mw, pl


def sm_rom(mw, player: int, base_rom: str, record=None) -> bytes:
    """AP's final ROM for the SM player. `record` (a dict), if given, gets the 4
    checksum bytes as they were before AP wrote the checksum."""
    import worlds.sm.Rom as Rom
    from worlds.sm import SMWorld
    from worlds import AutoWorld
    Rom.get_base_rom_path = lambda file_name="": base_rom
    import worlds.sm as smpkg
    world = mw.worlds[player]
    AutoWorld.call_all(mw, "pre_fill")
    AutoWorld.call_all(mw, "post_fill")
    SMWorld.stage_post_fill(mw)
    patcher = world.variaRando.PatchRom(world.APPrePatchRom, world.APPostPatchRom)
    patch = patcher.romFile.getPatchDict()
    rom = bytearray(Rom.get_base_rom_bytes(base_rom))
    for addr, data in patch.items():
        addr = int(addr)
        if addr + len(data) > len(rom):
            rom.extend(b"\0" * (addr + len(data) - len(rom)))
        rom[addr:addr + len(data)] = bytes(data)
    if record is not None:
        record["pre_checksum"] = list(rom[0x7FDC:0x7FE0])
    return bytes(Rom.SMPatchExtensions.write_crc(None, bytes(rom)))


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    spoiler = json.loads(Path(sys.argv[3]).read_text())
    games = spoiler.get("games", ["sm"])
    pls = [(p["location"], p["game"], p["item"], p["item_game"], p["progression"]) for p in spoiler["placements"]]
    mw, pl = build_multiworld(options, pls, games)
    rom = sm_rom(mw, pl["sm"], sys.argv[2])
    Path(sys.argv[4]).write_bytes(rom)
    print(f"wrote {sys.argv[4]} ({len(rom)} bytes)")


if __name__ == "__main__":
    main()
