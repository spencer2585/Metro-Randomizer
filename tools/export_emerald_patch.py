"""
Export everything needed to build a Pokemon Emerald ROM for an option preset,
without Python at generation time. Same idea as export_frlg_patch.py, and the
output is read by the same Rust builder (romgen::gen3):

  1. build and fill the world in AP with the preset's options,
  2. run AP's own generate_output and take its token list from the patch file,
  3. drop every token that depends on item placement (item ids at locations, the
     "found X's ITEM" name tables, player names),
  4. write what's left, plus what the patcher needs to redo the dropped part.

Emerald has one ROM revision (USA/Europe), saved as "rev0".

    python export_emerald_patch.py options.json out_dir
"""

import json
import struct
import sys
import tempfile
import zipfile
from importlib import import_module
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from export_frlg_patch import parse_tokens, encode_tokens  # noqa: E402

GAME = "Pokemon Emerald"


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    out_dir = Path(sys.argv[2])
    out_dir.mkdir(parents=True, exist_ok=True)

    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld
    from Fill import distribute_items_restrictive
    from worlds.Files import APTokenTypes

    world_type = AutoWorldRegister.world_types[GAME]
    pkg = "worlds.pokemon_emerald"
    dmod = import_module(pkg + ".data")
    data, base = dmod.data, dmod.BASE_OFFSET
    util = import_module(pkg + ".util")
    rom_mod = import_module(pkg + ".rom")

    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances",
             "generate_basic", "pre_fill")
    mw = setup_multiworld(world_type, steps, seed=1, options=options)
    distribute_items_restrictive(mw)
    world = mw.worlds[1]

    unsupported = [o for o in ("remote_items", "trainersanity", "free_fly_location", "music", "fanfares",
                               "enable_wonder_trading", "death_link")
                   if getattr(world.options, o).value]
    if unsupported:
        sys.exit(f"options our patcher doesn't handle yet: {unsupported}")

    with tempfile.TemporaryDirectory() as tmp:
        if hasattr(world_type, "stage_generate_output"):
            world_type.stage_generate_output(mw, tmp)
        world.generate_output(tmp)
        patch_file = next(Path(tmp).glob("*.apemerald"))
        with zipfile.ZipFile(patch_file) as z:
            tokens = parse_tokens(z.read("token_data.bin"))

    ra = data.rom_addresses
    real = [l for l in world.get_locations() if l.address is not None]
    dyn = []
    for loc in real:
        addrs = loc.item_address if isinstance(loc.item_address, list) else [loc.item_address]
        dyn += [(a, a + 2) for a in addrs]
    dyn.append((ra["gArchipelagoPlayerNames"], ra["gArchipelagoPlayerNames"] + 17 * 50))
    dyn.append((ra["gArchipelagoItemNames"], ra["gArchipelagoItemNames"] + 36 * 250))
    dyn.append((ra["gArchipelagoNameTable"], ra["gArchipelagoNameTable"] + 5 * len(real)))

    def is_dynamic(off, size):
        return any(off < b and off + size > a for a, b in dyn)

    kept = [t for t in tokens if not (t[0] == APTokenTypes.WRITE and is_dynamic(t[1], len(t[2])))]
    (out_dir / "static_tokens_rev0.bin").write_bytes(encode_tokens(kept))
    print(f"{len(tokens)} tokens, {len(tokens) - len(kept)} placement-dependent dropped")

    blob = import_module("pkgutil").get_data(pkg, "data/base_patch.bsdiff4")
    (out_dir / "base_patch_rev0.bsdiff4").write_bytes(blob)

    options_addr = ra["gArchipelagoOptions"]
    out = {
        "format": 1,
        "game": GAME,
        "game_version": "emerald",
        "source_md5": {"rev0": rom_mod.PokemonEmeraldProcedurePatch.hash},
        "options": options,
        "addresses": {"rev0": {
            "player_names": ra["gArchipelagoPlayerNames"],
            "item_names": ra["gArchipelagoItemNames"],
            "name_table": ra["gArchipelagoNameTable"],
            # gArchipelagoOptions + 0x09: exp modifier (%, u16)
            "exp_multiplier": options_addr + 0x09,
        }},
        # How rom.py lays out the "found X's ITEM" tables (FRLG's differ).
        "name_tables": {"entry_size": 5, "max_players": 50, "item_names_bytes": 36 * 250,
                        "own_items": False, "own_name": False},
        "charmap": {c: b for c, b in util.CHARACTER_ENCODING_MAP.items()},
        "locations": {
            loc.name: {"flag": loc.address - base,
                       "item_address": {"rev0": loc.item_address if isinstance(loc.item_address, list)
                                        else [loc.item_address]}}
            for loc in real
        },
        # ROM item ids (AP's id minus BASE_OFFSET).
        "item_codes": {name: code - base for name, code in world.item_name_to_id.items()},
        "foreign_item_code": data.constants["ITEM_ARCHIPELAGO_PROGRESSION"],
        # What the play session needs (mirrors AP's Emerald BizHawk client, client.py).
        "client": {
            "ram": {"rev0": {n: data.ram_addresses[n] for n in
                             ("gMain", "gSaveBlock1Ptr", "gSaveBlock2Ptr", "gArchipelagoReceivedItem",
                              "gPlayerParty")} | {
                # Not in AP's symbols: found by scanning RAM for the context's command
                # table pointers (teleports start a warp script through it).
                "sGlobalScriptContext": 0x03000E40}},
            # sWarpDestination (see export_doors.py).
            "warp_destination": 0x02032568,
            # gMain + 4 (the callback) == CB2_Overworld + 1 (thumb) in the overworld
            "in_overworld_offset": 4,
            "in_overworld_value": data.ram_addresses["CB2_Overworld"] + 1,
            "flags_offset": 0x1450,
            "flags_len": 0x12C,
            "received_count_offset": 0x3778,
            "item_id_offset": base,
        },
    }
    client_mod = import_module(pkg + ".client")
    goal = world.options.goal.value
    out["client"]["goal_flag"] = {0: client_mod.DEFEATED_WALLACE_FLAG, 1: client_mod.DEFEATED_STEVEN_FLAG,
                                  2: client_mod.DEFEATED_NORMAN_FLAG}[goal]
    (out_dir / "patch.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
    print(f"wrote {out_dir} ({len(real)} locations)")


if __name__ == "__main__":
    main()
