"""
Export everything needed to build a Pokemon FRLG ROM for a given option preset,
without Python at generation time.

AP builds a FRLG ROM as: base ROM -> bsdiff4 base patch -> list of "tokens"
(write these bytes at this offset). Most tokens depend only on options; a few
depend on where items were placed. This script:

  1. builds and fills the world in AP with the preset's options,
  2. runs AP's own generate_output to get the token lists (rev0 and rev1 ROMs),
  3. drops every token that depends on item placement (item ids, item ball
     graphics, the "found X's ITEM" name tables, the player name),
  4. writes what's left, plus the data our Rust patcher needs to write the
     placement-dependent part itself.

    python export_frlg_patch.py options.json out_dir
"""

import json
import shutil
import struct
import sys
import tempfile
from importlib import import_module
from pathlib import Path


def parse_tokens(blob: bytes):
    """AP token binary: u32 count, then (u8 type, u32 offset, u32 size, data[size])."""
    count = int.from_bytes(blob[0:4], "little")
    pos, out = 4, []
    for _ in range(count):
        t = blob[pos]
        off = int.from_bytes(blob[pos + 1:pos + 5], "little")
        size = int.from_bytes(blob[pos + 5:pos + 9], "little")
        out.append((t, off, blob[pos + 9:pos + 9 + size]))
        pos += 9 + size
    return out


def encode_tokens(tokens) -> bytes:
    out = bytearray(struct.pack("<I", len(tokens)))
    for t, off, data in tokens:
        out += struct.pack("<BII", t, off, len(data)) + data
    return bytes(out)


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    out_dir = Path(sys.argv[2])
    out_dir.mkdir(parents=True, exist_ok=True)

    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld
    from Fill import distribute_items_restrictive
    from worlds.Files import APTokenTypes

    world_type = AutoWorldRegister.world_types["Pokemon FireRed and LeafGreen"]
    pkg = world_type.__module__.rsplit(".", 1)[0]
    data = import_module(pkg + ".data").data
    util = import_module(pkg + ".util")

    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances",
             "generate_basic", "pre_fill")
    mw = setup_multiworld(world_type, steps, seed=1, options=options)
    distribute_items_restrictive(mw)
    world = mw.worlds[1]

    unsupported = []
    for opt in ("remote_items", "item_appearance_matches_contents", "level_scaling", "kanto_trainersanity",
                "sevii_trainersanity"):
        if getattr(world.options, opt).value:
            unsupported.append(opt)
    if world.options.shop_prices.value or any(
            l.name in import_module(pkg + ".groups").location_groups["Shops"] for l in mw.get_locations(1) if l.address):
        unsupported.append("shuffled shops / shop prices")
    if unsupported:
        sys.exit(f"options our patcher doesn't handle yet: {unsupported}")

    with tempfile.TemporaryDirectory() as tmp:
        world_type.stage_generate_output(mw, tmp)
        world.generate_output(tmp)

    version = world.options.game_version.current_key  # "firered" / "leafgreen"
    keys = {"rev0": version, "rev1": f"{version}_rev1"}

    # Addresses whose contents depend on placement (per revision).
    def ranges(key):
        r = []
        for loc in world.get_locations():
            if loc.address is None:
                continue
            addrs = loc.item_address[key]
            for a in (addrs if isinstance(addrs, list) else [addrs]):
                r.append((a, a + 2))
            g = loc.graphic_address[key]
            if g:
                r.append((g, g + 1))
        ra = data.rom_addresses
        n_real = sum(1 for loc in world.get_locations() if loc.address is not None)
        r.append((ra["gArchipelagoPlayerNames"][key], ra["gArchipelagoPlayerNames"][key] + 17 * 1000))
        r.append((ra["gArchipelagoItemNames"][key], ra["gArchipelagoItemNames"][key] + 36 * 2000))
        r.append((ra["gArchipelagoNameTable"][key], ra["gArchipelagoNameTable"][key] + 6 * n_real))
        for extra in extra_writes(key):
            r.append((extra["address"], extra["address"] + 2))
        return r

    def extra_writes(key):
        # Other places rom.py copies a location's item id to (besides its item_address).
        pc = data.rom_addresses["gArchipelagoOptions"][key] + data.ap_offsets["pcItemId"]
        return [{"location": "Player's PC - Item", "address": pc}]

    revisions = {}
    for rev, key in keys.items():
        tokens = parse_tokens(world.patch_data.get_rev_token_bytes(key))
        dyn = ranges(key)

        def is_dynamic(off, size):
            return any(off < b and off + size > a for a, b in dyn)

        kept = [t for t in tokens if not (t[0] == APTokenTypes.WRITE and is_dynamic(t[1], len(t[2])))]
        (out_dir / f"static_tokens_{rev}.bin").write_bytes(encode_tokens(kept))
        print(f"{rev}: {len(tokens)} tokens, {len(tokens) - len(kept)} placement-dependent dropped")
        revisions[rev] = {
            "player_names": data.rom_addresses["gArchipelagoPlayerNames"][key],
            "item_names": data.rom_addresses["gArchipelagoItemNames"][key],
            "name_table": data.rom_addresses["gArchipelagoNameTable"][key],
            # Exp multiplier (%, u16): written per run (the "Experience Multiplier" game option).
            "exp_multiplier": data.rom_addresses["gArchipelagoOptions"][key] + data.ap_offsets["expMultiplier"],
        }

    # Base patches (rev0 = v1.0 ROM, rev1 = v1.1; the patcher picks by ROM byte 0xBC).
    src = Path(sys.modules[pkg].__file__).parent / "data"
    base = {"firered": "base_patch_firered", "leafgreen": "base_patch_leafgreen"}[version]
    blob_src = import_module("pkgutil")
    for rev, suffix in (("rev0", ""), ("rev1", "_rev1")):
        blob = blob_src.get_data(pkg, f"data/{base}{suffix}.bsdiff4")
        (out_dir / f"base_patch_{rev}.bsdiff4").write_bytes(blob)

    rom_hashes = import_module(pkg + ".rom")
    md5 = {"firered": [rom_hashes.FIRERED_REV0_HASH, rom_hashes.FIRERED_REV1_HASH],
           "leafgreen": [rom_hashes.LEAFGREEN_REV0_HASH, rom_hashes.LEAFGREEN_REV1_HASH]}[version]

    locations = {}
    for loc in world.get_locations():
        if loc.address is None:
            continue
        locations[loc.name] = {
            "flag": loc.address,
            "item_address": {rev: (loc.item_address[k] if isinstance(loc.item_address[k], list)
                                   else [loc.item_address[k]]) for rev, k in keys.items()},
        }

    out = {
        "format": 1,
        "extra_item_writes": {rev: extra_writes(k) for rev, k in keys.items()},
        "game": "Pokemon FireRed and LeafGreen",
        "game_version": version,
        "source_md5": {"rev0": md5[0], "rev1": md5[1]},
        "options": json.loads(Path(sys.argv[1]).read_text()),
        "addresses": revisions,
        "charmap": {c: b for c, b in util.CHARACTER_ENCODING_MAP.items()},
        "locations": locations,
        "item_codes": {name: code for name, code in world.item_name_to_id.items()},
        # What another game's item looks like in this ROM.
        "foreign_item_code": data.constants["ITEM_ARCHIPELAGO_PROGRESSION"],
        # What the play session needs (mirrors AP's FRLG BizHawk client, client.py).
        "client": {
            "ram": {rev: {name: data.ram_addresses[name][k] for name in
                          ("gMain", "gSaveBlock1Ptr", "gSaveBlock2Ptr", "gArchipelagoReceivedItem", "gPlayerParty")}
                    for rev, k in keys.items()},
            # sWarpDestination: see export_doors.py.
            "warp_destination": 0x02032060,
            "in_overworld_offset": 0x038,     # gMain + this == 1 in the overworld
            "flags_offset": 0x1130,           # save block 1: event flags (location id = flag)
            "flags_len": 0x120,
            "received_count_offset": 0x3DE8,  # save block 1: items received so far (u16)
            "goal_flag": data.constants["FLAG_DEFEATED_CHAMP_REMATCH" if world.options.goal.value == 1
                                        else "FLAG_DEFEATED_CHAMP"],
        },
    }
    # Not in AP's symbols: found by scanning RAM on v1.0 for the script context's
    # command table pointers (teleports start a warp script through it). Every RAM
    # symbol sits at the same address in v1.1.
    for ram in out["client"]["ram"].values():
        ram["sGlobalScriptContext"] = 0x03000EB0
    (out_dir / "patch.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
    print(f"wrote {out_dir} ({version}, {len(locations)} locations)")


if __name__ == "__main__":
    main()
