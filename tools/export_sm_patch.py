"""
Export everything needed to build a Super Metroid ROM for a preset, without Python at
generation time.

AP's SM ROM is VARIA's patcher plus AP's multiworld basepatch (worlds/sm). For our
item pool (fixed at export: VARIA picks the ammo split once, at seed 1) almost all
of it depends only on options. The placement-dependent writes are:

  * rando_item_table: 8 bytes per location (destination type, item id, owner's
    player-table index, progression flag),
  * message_item_names: the name of each other-game item, 64 bytes each,
  * the player name/id tables and config_player_id,
  * the item PLM word at each location (only the visibility and "nothing" matter:
    every real item uses AP's generic PLM),
  * the Morph Ball eye check (wakes on whatever item is at Morphing Ball),
  * the credits spoiler (item -> location list),
  * the SNES checksum.

This script builds AP's ROM for one AP-filled seed and saves:

  static.bsdiff4  that ROM as a patch against the user's JU ROM,
  patch.json      what the Rust builder (romgen::sm) needs for the writes above.

    python export_sm_patch.py options.json sm_ju.sfc out_dir
"""

import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))


def snes_to_pc(a: int) -> int:
    return ((a & 0x7F0000) >> 1) | (a & 0x7FFF)


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    base_rom, out_dir = sys.argv[2], Path(sys.argv[3])
    out_dir.mkdir(parents=True, exist_ok=True)

    import bsdiff4
    from worlds.AutoWorld import AutoWorldRegister
    from Fill import distribute_items_restrictive
    from test.general import setup_multiworld
    import worlds.sm as smpkg
    from worlds.sm import Rom as SmRom, get_sm_symbols
    from worlds.sm.variaRandomizer.rom.rompatcher import RomPatcher
    from worlds.sm.variaRandomizer.rando.Items import ItemManager
    from worlds.sm.variaRandomizer.graph.vanilla.graph_locations import locationsDict
    from worlds.sm.variaRandomizer.utils.parameters import Knows
    from sm_ap_rom import build_multiworld, sm_rom

    wt = AutoWorldRegister.world_types["Super Metroid"]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances",
             "generate_basic", "pre_fill")
    mw = setup_multiworld(wt, steps, seed=1, options=options)
    distribute_items_restrictive(mw)
    placements = [(l.name, "sm", l.item.name, "sm", l.item.advancement) for l in mw.get_locations(1)]
    nothing = [p for p in placements if p[2] in ("Nothing", "No Energy")]
    if nothing:
        sys.exit(f"the item pool has {len(nothing)} Nothing items; the Rust builder doesn't handle them")

    # Record where VARIA writes each location's item PLM, and its PLM code per item.
    plm = {}
    wi = RomPatcher.writeItem

    def write_item(self, itemLoc):
        plm[itemLoc.Location.Name] = self.getLocAddresses(itemLoc.Location)
        return wi(self, itemLoc)

    RomPatcher.writeItem = write_item
    mw2, pl = build_multiworld(options, placements)
    world = mw2.worlds[1]
    rec = {}
    rom = sm_rom(mw2, pl["sm"], base_rom, rec)
    RomPatcher.writeItem = wi

    base = SmRom.get_base_rom_bytes(base_rom)
    (out_dir / "static.bsdiff4").write_bytes(bsdiff4.diff(bytes(base), rom))

    symbols = get_sm_symbols(str(Path(smpkg.__file__).parent / "data" / "SMBasepatch_prebuilt" / "sm-basepatch-symbols.json"))
    sym = lambda n: symbols[n]["offset_within_rom_file"]

    def vanilla_item(v):
        if v.isBoss():
            return None
        if v.VanillaItemType:
            return ItemManager.Items[v.VanillaItemType].Name
        for word, item in (("Super", "Super Missile"), ("Missile", "Missile"), ("Power Bomb", "Power Bomb"),
                           ("Energy Tank", "Energy Tank"), ("Reserve Tank", "Reserve Tank")):
            if word in v.Name:
                return item
        raise SystemExit(f"no vanilla item for {v.Name}")

    locations = {}
    for loc in mw2.get_locations(1):  # AP's order (other-game item names are numbered in it)
        v = locationsDict[loc.name]
        locations[loc.name] = {
            "id": v.Id,
            "boss": v.isBoss(),
            # Minibosses are progression items locked at their location: AP's credits
            # spoiler counts them when lettering progression items.
            "miniboss": v.isBoss() and loc.item is not None and ItemManager.Items[loc.item.type].Category == "MiniBoss",
            "plm": plm.get(loc.name, []),
            "visibility": v.Visibility if not v.isBoss() else None,
            "credits_name": v.Name,
            "vanilla_item": vanilla_item(v),
        }
    items = {}
    for t, it in ItemManager.Items.items():
        if it.Id is None and it.Category != "Nothing":
            continue
        items[it.Name] = {
            "type": t, "id": it.Id, "code": it.Code, "category": it.Category, "class": it.Class,
            "item_bits": it.ItemBits, "beam_bits": it.BeamBits, "beam": ItemManager.isBeam(it),
        }
    out = {
        "format": 1,
        "source_md5": SmRom.SMJUHASH,
        "addresses": {
            "rando_item_table": sym("rando_item_table"),
            "message_item_names": sym("message_item_names"),
            "player_name_table": sym("rando_player_name_table"),
            "player_id_table": sym("rando_player_id_table"),
            "config_player_id": sym("config_player_id"),
            "morph_eye": [snes_to_pc(0xa890e6), snes_to_pc(0xa8e8b2)],
            "credits_spoiler": snes_to_pc(0xded240),
            "checksum": 0x7FDC,
            "rom_name": 0x7FC0,
        },
        "pre_checksum": rec["pre_checksum"],
        "player_limit": SmRom.SM_ROM_PLAYERDATA_COUNT,
        "vanilla_item_types": 21,
        "archipelago_item_id": ItemManager.Items["ArchipelagoItem"].Id,
        "location_order": list(locations),
        "locations": locations,
        "items": items,
        # writeSpoiler's standard order of majors.
        "credits_items": ["Missile", "Super Missile", "Power Bomb", "Charge Beam", "Ice Beam", "Wave Beam",
                          "Spazer", "Plasma Beam", "Varia Suit", "Gravity Suit", "Morph Ball", "Bomb",
                          "Spring Ball", "Screw Attack", "Hi-Jump Boots", "Space Jump", "Speed Booster",
                          "Grappling Beam", "X-Ray Scope"],
    }
    (out_dir / "patch.json").write_text(json.dumps(out, indent=1))

    # AP's item and location ids and the item pool, for export_sm_logic.py (the logic
    # itself comes from sm-json-data). Ammo and tanks are all progression: the logic
    # counts packs and tanks.
    counts = {}
    for loc, _, item, _, prog in placements:
        if loc in locationsDict and locationsDict[loc].isBoss():
            continue
        counts[item] = counts.get(item, 0) + 1
    ap_items = {
        "location_ids": {n: i for n, i in wt.location_name_to_id.items()},
        "items": [{"name": n, "id": i, "classification": "progression" if n not in ("Nothing", "No Energy") else "filler"}
                  for n, i in wt.item_name_to_id.items()],
        "pool": [{"name": n, "classification": "progression", "count": c} for n, c in counts.items()],
    }
    (out_dir / "ap_items.json").write_text(json.dumps(ap_items, indent=1))
    print(f"static.bsdiff4 + patch.json: {len(locations)} locations, {len(items)} item types")


if __name__ == "__main__":
    main()
