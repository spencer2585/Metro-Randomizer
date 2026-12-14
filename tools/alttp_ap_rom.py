"""
Build the ROM AP itself would produce for an ALttP placement (helper for the
other ALttP tools; also runnable on its own).

    python alttp_ap_rom.py options.json jp_rom.sfc spoiler.json out.sfc [player name]
"""

import json
import sys
import tempfile
from pathlib import Path


def build_ap_rom(options: dict, jp_rom: str, placements, player_name: str = "Player", seed: int = 1) -> bytes:
    import worlds.alttp as alttp_pkg
    import worlds.alttp.Rom as Rom
    from test.general import setup_multiworld
    from worlds.AutoWorld import AutoWorldRegister

    Rom.get_base_rom_path = lambda file_name="": jp_rom
    alttp_pkg.get_base_rom_path = Rom.get_base_rom_path

    world_type = AutoWorldRegister.world_types["A Link to the Past"]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances", "generate_basic")
    mw = setup_multiworld(world_type, steps, seed=seed, options=options)
    mw.player_name[1] = player_name
    # Per-player cosmetics AP's Generate.py normally sets from the YAML.
    mw.sprite = {1: None}
    mw.sprite_pool = {1: []}
    world = mw.worlds[1]
    for loc_name, item_name in placements:
        mw.get_location(loc_name, 1).place_locked_item(world.create_item(item_name))

    with tempfile.TemporaryDirectory() as tmp:
        world_type.stage_generate_output(mw, tmp)
    world.pushed_shop_inventories.wait()

    rom = Rom.LocalRom(jp_rom)
    Rom.patch_rom(mw, rom, 1)
    o = world.options
    palettes = {k: v.current_key for k, v in {
        "dungeon": o.uw_palettes, "overworld": o.ow_palettes, "hud": o.hud_palettes,
        "sword": o.sword_palettes, "shield": o.shield_palettes}.items()}
    Rom.apply_rom_settings(rom, o.heartbeep.current_key, o.heartcolor.current_key, o.quickswap,
                           o.menuspeed.current_key, o.music, None, None, palettes, mw, 1, True,
                           reduceflashing=o.reduceflashing, triforcehud=o.triforcehud.current_key,
                           deathlink=o.death_link, allowcollect=o.allow_collect)
    return bytes(rom.buffer)


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    spoiler = json.loads(Path(sys.argv[3]).read_text())
    name = sys.argv[5] if len(sys.argv) > 5 else "Player"
    rom = build_ap_rom(options, sys.argv[2], spoiler["placements"], name)
    Path(sys.argv[4]).write_bytes(rom)
    print(f"wrote {sys.argv[4]} ({len(rom)} bytes)")


if __name__ == "__main__":
    main()
