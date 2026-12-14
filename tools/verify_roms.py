"""
Check the ROMs our Rust patcher builds for a run (one or both games) against the ROMs AP
builds for the same multiworld (each of our games = one AP player, slot names =
our game ids, in spoiler order).

    python verify_roms.py spoiler.json frlg_options.json firered.gba ours.gba \
        alttp_options.json jp.sfc ours.sfc alttp_preset_dir

  * FRLG: byte-identical.
  * ALttP: identical outside the text block / credits / title code / checksum;
    every placement-dependent message equals AP's, except the silver-arrow hints
    where AP picks a bow location at random (ours must name one AP could name);
    every other message is our preset's.
  * A game that isn't in the run can be given as "-" for its ROM paths.
"""

import itertools
import json
import sys
import tempfile
from pathlib import Path


FRLG, ALTTP = "Pokemon FireRed and LeafGreen", "A Link to the Past"


def apply_tokens(rom: bytearray, blob: bytes) -> None:
    count = int.from_bytes(blob[0:4], "little")
    pos = 4
    for _ in range(count):
        t, off = blob[pos], int.from_bytes(blob[pos + 1:pos + 5], "little")
        size = int.from_bytes(blob[pos + 5:pos + 9], "little")
        data = blob[pos + 9:pos + 9 + size]
        if t == 0:
            rom[off:off + size] = data
        elif t in (1, 2):
            length, value = int.from_bytes(data[:4], "little"), int.from_bytes(data[4:], "little")
            rom[off:off + length] = rom[value:value + length] if t == 1 else bytes([value] * length)
        else:
            arg = data[0]
            rom[off] = rom[off] & arg if t == 3 else rom[off] | arg if t == 4 else rom[off] ^ arg
        pos += 9 + size


def main() -> None:
    spoiler = json.loads(Path(sys.argv[1]).read_text())
    read = lambda f: Path(f).read_bytes() if Path(f).exists() else b""  # a game not in the run can be "-"
    frlg_opts, frlg_base, frlg_ours = json.loads(Path(sys.argv[2]).read_text()), read(sys.argv[3]), read(sys.argv[4])
    alttp_opts, jp, alttp_ours = json.loads(Path(sys.argv[5]).read_text()), sys.argv[6], read(sys.argv[7])
    patch = json.loads((Path(sys.argv[8]) / "patch.json").read_text())

    import bsdiff4
    import pkgutil
    import worlds.alttp as alttp_pkg
    import worlds.alttp.Rom as Rom
    import worlds.alttp.Text as Text
    from BaseClasses import ItemClassification
    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld
    from worlds import AutoWorld

    Rom.get_base_rom_path = lambda file_name="": jp
    alttp_pkg.get_base_rom_path = Rom.get_base_rom_path

    games = spoiler["games"]
    ap_name = {"frlg": FRLG, "alttp": ALTTP}
    opts = {"frlg": frlg_opts, "alttp": alttp_opts}
    types = [AutoWorldRegister.world_types[ap_name[g]] for g in games]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances", "generate_basic")
    # Each world gets the random state it has as player 1 of a one-game seed 1,
    # which is what our presets were exported with: the option-dependent random
    # bits (flavour, cosmetics) then match and only placement effects remain.
    states = {g: setup_multiworld(AutoWorldRegister.world_types[ap_name[g]], (), seed=1, options=opts[g]).worlds[1].random.getstate()
              for g in games}
    mw = setup_multiworld(types, (), seed=1, options=[opts[g] for g in games])
    for i, g in enumerate(games):
        mw.worlds[i + 1].random.setstate(states[g])
    for step in steps:
        AutoWorld.call_all(mw, step)
    pl = {g: i + 1 for i, g in enumerate(games)}
    for g, p in pl.items():
        mw.player_name[p] = g
    mw.sprite = {p: None for p in pl.values()}
    mw.sprite_pool = {p: [] for p in pl.values()}

    for p in spoiler["placements"]:
        item = mw.worlds[pl[p["item_game"]]].create_item(p["item"])
        if p["progression"]:
            item.classification |= ItemClassification.progression
        elif item.advancement and p["item"] in ("Boss Heart Container", "Piece of Heart"):
            item.classification = ItemClassification.filler
        mw.get_location(p["location"], pl[p["game"]]).place_locked_item(item)

    captured = {}
    get_tt = Text.TextTable.getBytes

    def grab(self, pad=False):
        captured["tt"] = dict(self._text)
        return get_tt(self, pad)

    Text.TextTable.getBytes = grab
    ok = True
    with tempfile.TemporaryDirectory() as tmp:
        for t in set(types):
            t.stage_generate_output(mw, tmp)

        # ---- FRLG ----
        if "frlg" not in pl:
            pass
        else:
          fw = mw.worlds[pl["frlg"]]
          fw.generate_output(tmp)
          version = fw.options.game_version.current_key
          rev1 = frlg_base[0xBC] == 1
          pkg = type(fw).__module__.rsplit(".", 1)[0]
          theirs = bytearray(bsdiff4.patch(frlg_base, pkgutil.get_data(pkg, f"data/base_patch_{version}{'_rev1' if rev1 else ''}.bsdiff4")))
          apply_tokens(theirs, fw.patch_data.get_rev_token_bytes(f"{version}_rev1" if rev1 else version))
          diffs = [i for i in range(min(len(theirs), len(frlg_ours))) if theirs[i] != frlg_ours[i]]
          same = not diffs and len(theirs) == len(frlg_ours)
          ok &= same
          print(f"FRLG: {'identical to AP' if same else f'DIFFERENT, {len(diffs)} bytes, e.g. ' + str([hex(d) for d in diffs[:8]])}")

    # ---- ALttP ----
    if "alttp" not in pl:
        print("PASS" if ok else "FAIL")
        sys.exit(0 if ok else 1)
    ap_pl = pl["alttp"]
    aw = mw.worlds[ap_pl]
    aw.pushed_shop_inventories.wait()
    rom = Rom.LocalRom(jp)
    Rom.patch_rom(mw, rom, ap_pl)
    o = aw.options
    palettes = {k: v.current_key for k, v in {
        "dungeon": o.uw_palettes, "overworld": o.ow_palettes, "hud": o.hud_palettes,
        "sword": o.sword_palettes, "shield": o.shield_palettes}.items()}
    Rom.apply_rom_settings(rom, o.heartbeep.current_key, o.heartcolor.current_key, o.quickswap,
                           o.menuspeed.current_key, o.music, None, None, palettes, mw, ap_pl, True,
                           reduceflashing=o.reduceflashing, triforcehud=o.triforcehud.current_key,
                           deathlink=o.death_link, allowcollect=o.allow_collect)
    Text.TextTable.getBytes = get_tt
    theirs, ours, ap = bytes(rom.buffer), alttp_ours, captured["tt"]

    t, c = patch["text"], patch["credits"]
    skip = set(range(t["start"], t["start"] + t["size"]))
    skip |= set(range(c["data_address"], c["data_address"] + 0x400))
    skip |= set(range(c["pointers_address"], c["pointers_address"] + 2 * (len(c["order"]) + 1)))
    skip |= set(range(patch["title_code_address"], patch["title_code_address"] + 5))
    skip |= set(range(0x7FDC, 0x7FE0))
    diffs = [i for i in range(len(theirs)) if i not in skip and theirs[i] != ours[i]]
    ok &= not diffs and len(theirs) == len(ours)
    foreign_here = sum(1 for p in spoiler["placements"] if p["game"] == "alttp" and p["item_game"] != "alttp")
    print(f"ALttP ({foreign_here} other-game items in it): outside text/credits {len(diffs)} differing bytes"
          + ("" if not diffs else f", e.g. {[hex(d) for d in diffs[:10]]}"))

    # Silver-arrow hints AP could pick (any matching bow location, any world).
    enc = Text.CompressedTextMapper.convert

    def loc_hint(loc):
        h = loc.hint_text
        if loc.player != ap_pl:
            h += f" in {mw.player_name[loc.player]}'s world"
        return bytes(enc("Did you find the silver arrows" + " %s?" % h.replace("Ganon's", "my")))

    silvers = mw.find_item_locations("Silver Bow", ap_pl, True)
    bows = silvers or mw.find_item_locations("Progressive Bow", ap_pl, True)
    allowed = {loc_hint(l) for l in bows} or {bytes.fromhex(t["silver_none"])}
    dynamic = {"mastersword_pedestal_translated", "tablet_ether_book", "tablet_bombos_book", "bomb_shop",
               "sahasrahla_bring_courage"} | ({"zora_tells_cost"} - set(t["static"])) | ({"bottle_vendor_choice"} - set(t["static"]))
    block_ok = False
    for main_s, alt_s in itertools.product(allowed, repeat=2):
        parts = []
        for k in t["order"]:
            if k in dynamic:
                parts.append(bytes(ap[k]))
            elif k == "ganon_phase_3_no_silvers":
                parts.append(main_s)
            elif k == "ganon_phase_3_no_silvers_alt":
                parts.append(alt_s)
            else:
                parts.append(bytes.fromhex(t["static"][k]))
        block = b"".join(parts)
        if ours[t["start"]:t["start"] + len(block)] == block:
            block_ok = True
            break
    ok &= block_ok
    print(f"  text block = AP's placement messages + preset text (silver hint is one AP could pick): {block_ok}")

    # Credits: AP looks scene texts up by item code (whatever game the item is from).
    data, ptrs = bytearray(), []
    for scene in c["order"]:
        sc = c["scenes"][scene]
        ptrs.append(len(data))
        hexs = sc["static"]
        if sc.get("location"):
            code = mw.get_location(sc["location"], ap_pl).item.code
            hexs = sc["by_code"].get(str(code), sc["static"])
        data += bytes.fromhex(hexs)
    ptrs.append(len(data))
    cred_ok = ours[c["data_address"]:c["data_address"] + len(data)] == data and \
        ours[c["pointers_address"]:c["pointers_address"] + 2 * len(ptrs)] == b"".join(p.to_bytes(2, "little") for p in ptrs)
    ok &= cred_ok
    print(f"  credits: {cred_ok}")
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
