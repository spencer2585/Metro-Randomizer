"""
Export everything needed to build an ALttP ROM for a preset, without Python at
generation time.

AP's ALttP ROM is made by worlds/alttp/Rom.py patch_rom(). Almost all of it depends
only on options. The parts that depend on item placement are:

  * the item byte at each location (dungeon items use their "native" codes),
  * prize data for the 10 boss prizes, plus the dungeon music pendant/crystal choice,
  * a handful of text messages (pedestal, tablets, silver-arrow hint, bomb shop,
    Sahasrahla) inside the compressed text block,
  * five credits scenes,
  * the title-screen hash code and the SNES checksum.

This script builds AP's ROM once for an AP-filled seed while recording every byte
those writes touch, then saves:

  static.bsdiff4  the ROM with all those writes undone, as a patch against the
                  user's Japanese v1.0 ROM (like AP's own .aplttp files),
  patch.json      addresses and item codes for the placement writes, the text table
                  (static messages + pre-encoded variants for the dynamic ones) and
                  the credits scenes (static + variants).

Text uses fixed choices where AP picks randomly (e.g. flavour text), so ROMs from
our patcher match AP's everywhere except those cosmetic picks.

    python export_alttp_patch.py options.json jp_rom.sfc out_dir
"""

import json
import sys
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

DYNAMIC_SITES = (
    "rom.write_byte(location_address, itemid)",
    "rom.write_byte(address, value)",
    "rom.write_byte(music_address, music)",
    "rom.write_bytes(0xE0000, tt.getBytes())",
    "rom.write_bytes(0x181500, data)",
    "rom.write_bytes(0x76CC0,",
    "rom.write_bytes(0x180215, code)",
    "rom.write_bytes(0x195FFC",
    "rom.write_bytes(0x7FC0, rom.name)",
    "rom.write_byte(location.player_address",
    "self.write_bytes(0x7FDC,",
)

DYNAMIC_TEXT = ("mastersword_pedestal_translated", "tablet_ether_book", "tablet_bombos_book",
                "ganon_phase_3_no_silvers", "ganon_phase_3_no_silvers_alt", "bomb_shop",
                "sahasrahla_bring_courage", "zora_tells_cost", "bottle_vendor_choice")
# Single writes in patch_rom that depend on what one location holds.
CONDITIONS = [
    ("Link's Uncle", ["Master Sword", "Tempered Sword", "Fighter Sword", "Golden Sword", "Progressive Sword"]),
    ("Tower of Hera - Basement Cage", ["Small Key (Tower of Hera)"]),
]
DYNAMIC_CREDITS = {  # scene -> (location, credit-text table attribute on the world)
    "zora": ("King Zora", "zora_credit_texts"),
    "witch": ("Potion Shop", "magicshop_credit_texts"),
    "grove": ("Flute Spot", "fluteboy_credit_texts"),
    "kakariko2": ("Sick Kid", "sickkid_credit_texts"),
    "pedestal": ("Master Sword Pedestal", "pedestal_credit_texts"),
}


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    jp_rom, out_dir = sys.argv[2], Path(sys.argv[3])
    out_dir.mkdir(parents=True, exist_ok=True)

    import bsdiff4
    import worlds.alttp.Rom as Rom
    import worlds.alttp.Client as Client
    import worlds.alttp.Text as Text
    from Fill import distribute_items_restrictive
    from test.general import setup_multiworld
    from worlds.AutoWorld import AutoWorldRegister
    from worlds.alttp.Regions import old_location_address_to_new_location_address
    from alttp_ap_rom import build_ap_rom

    # ---- 1. an AP-filled placement to capture with ----
    world_type = AutoWorldRegister.world_types["A Link to the Past"]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances",
             "generate_basic", "pre_fill")
    mw = setup_multiworld(world_type, steps, seed=1, options=options)
    distribute_items_restrictive(mw)
    placements = [(l.name, l.item.name) for l in mw.get_locations(1) if l.address is not None]

    # ---- 2. build AP's ROM, recording old values under every dynamic write ----
    old = {}
    captured = {}
    wb, wbs = Rom.LocalRom.write_byte, Rom.LocalRom.write_bytes

    def dynamic_call() -> bool:
        for frame in traceback.extract_stack()[:-2]:
            if frame.line and any(frame.line.startswith(s) for s in DYNAMIC_SITES):
                return True
        return False

    def write_byte(self, a, v):
        if dynamic_call():
            old.setdefault(a, self.buffer[a])
        return wb(self, a, v)

    def write_bytes(self, a, vals):
        if dynamic_call():
            for i in range(len(vals)):
                old.setdefault(a + i, self.buffer[a + i] if a + i < len(self.buffer) else 0)
        return wbs(self, a, vals)

    get_tt, get_cr = Text.TextTable.getBytes, Text.Credits.get_bytes

    def tt_bytes(self, pad=False):
        captured["tt"] = self
        return get_tt(self, pad)

    def cr_bytes(self):
        captured["credits"] = self
        return get_cr(self)

    Rom.LocalRom.write_byte, Rom.LocalRom.write_bytes = write_byte, write_bytes
    Text.TextTable.getBytes, Text.Credits.get_bytes = tt_bytes, cr_bytes
    try:
        rom_a = bytearray(build_ap_rom(options, jp_rom, placements))
    finally:
        Rom.LocalRom.write_byte, Rom.LocalRom.write_bytes = wb, wbs
        Text.TextTable.getBytes, Text.Credits.get_bytes = get_tt, get_cr

    static = bytearray(rom_a)
    for a, v in old.items():
        static[a] = v

    # Options whose placement-dependent writes we don't reproduce yet.
    o = mw.worlds[1].options
    unsupported = [n for n, bad in (("map_shuffle", o.map_shuffle), ("standard mode", o.mode == "standard"),
                                     ("entrance_shuffle", o.entrance_shuffle != "vanilla"), ("shops", o.shop_item_slots),
                                     ("pot_shuffle", o.pot_shuffle), ("hints", o.hints), ("remote/multiworld", False)) if bad]
    if unsupported:
        sys.exit(f"options our patcher doesn't handle yet: {unsupported}")

    # ---- 2b. conditional writes: build AP's ROM with the location holding / not
    # holding one of the items, and record the bytes that change ----
    def excluded(addr):
        return (0xE0000 <= addr < 0xE0000 + Text.TextTable.SIZE or 0x181500 <= addr < 0x181900
                or 0x76CC0 <= addr < 0x76CC0 + 40 or 0x180215 <= addr < 0x18021A or 0x7FDC <= addr < 0x7FE0)

    conditions = []
    for loc_name, wanted in CONDITIONS:
        held = dict(placements)[loc_name]
        def variant(want_it: bool):
            pl = list(placements)
            i = next(k for k, (l, _) in enumerate(pl) if l == loc_name)
            if (pl[i][1] in wanted) == want_it:
                return pl
            j = next(k for k, (l, it) in enumerate(pl) if (it in wanted) == want_it and l != loc_name)
            pl[i], pl[j] = (pl[i][0], pl[j][1]), (pl[j][0], pl[i][1])
            return pl
        pl_t, pl_f = variant(True), variant(False)
        r_t, r_f = build_ap_rom(options, jp_rom, pl_t), build_ap_rom(options, jp_rom, pl_f)
        item_addrs = set()
        for l in mw.get_locations(1):
            if l.address is not None:
                item_addrs |= set(l.address) if isinstance(l.address, list) else {old_location_address_to_new_location_address.get(l.address, l.address)}
        changed = [a for a in range(len(r_t)) if r_t[a] != r_f[a] and not excluded(a) and a not in item_addrs]
        conditions.append({"location": loc_name, "items": wanted,
                           "if_true": {str(a): r_t[a] for a in changed}, "if_false": {str(a): r_f[a] for a in changed}})
        for a in changed:  # undo in the static image too
            old.setdefault(a, static[a])
        print(f"condition {loc_name}: {len(changed)} bytes")

    base = bytes(Rom.read_snes_rom(open(jp_rom, "rb")))
    (out_dir / "static.bsdiff4").write_bytes(bsdiff4.diff(base, bytes(static)))
    print(f"captured {len(old)} placement-dependent bytes; static patch {len((out_dir / 'static.bsdiff4').read_bytes())} bytes")

    # ---- 3. data for the placement writes ----
    # A fresh, unfilled world to read static location/item facts from.
    w2 = setup_multiworld(world_type, ("generate_early", "create_regions", "create_items", "set_rules",
                                       "connect_entrances", "generate_basic"), seed=1, options=options).worlds[1]
    tt = captured["tt"]
    enc = Text.CompressedTextMapper.convert

    locations = {}
    for loc in w2.get_locations():
        if loc.address is None or loc.shop_slot is not None:
            continue
        d = loc.parent_region.dungeon
        entry = {"dungeon": d.name if d else None, "hint": loc.hint_text, "player_address": loc.player_address}
        if loc.crystal:
            entry["prize_addresses"] = list(loc.address)
            entry["music_addresses"] = list(Rom.dungeon_music_addresses[loc.name])
        else:
            entry["address"] = old_location_address_to_new_location_address.get(loc.address, loc.address)
        locations[loc.name] = entry

    dungeon_items = {}
    for d in w2.dungeons.values():
        for it in d.all_items:
            dungeon_items[it.name] = d.name

    items = {}
    prizes = ["Red Pendant", "Blue Pendant", "Green Pendant"] + [f"Crystal {i}" for i in range(1, 8)]
    for name in sorted(set(w2.item_name_to_id) | set(prizes)):
        it = w2.create_item(name)
        code = it.code
        native = None
        if name in dungeon_items:
            native = 0x32 if it.bigkey else 0x24 if it.smallkey else 0x33 if it.map else 0x25 if it.compass else None
        items[name] = {
            "code": list(code) if isinstance(code, (tuple, list)) else code,
            "dungeon": dungeon_items.get(name),
            "native_code": native,  # used when it sits in its own dungeon
            "pendant": "Pendant" in name,
            "progressive_bow": name == "Progressive Bow",
            "silver_bow": name == "Silver Bow",
            "pedestal_text": hex_bytes(enc(it.pedestal_hint_text if it.pedestal_hint_text is not None else "Unknown Item")),
        }
        # King Zora / bottle merchant tell you what they sell (when scams are off).
        if w2.options.scams.gives_king_zora_hint:
            items[name]["zora_text"] = hex_bytes(enc(
                f"You got 500 rupees to buy {it.hint_text}\n  ≥ Duh\n    Oh carp\n{{CHOICE}}"))
        if w2.options.scams.gives_bottle_merchant_hint:
            items[name]["bottle_text"] = hex_bytes(enc(
                f"I gots {it.hint_text}\nYous gots 100 rupees?\n  ≥ I want\n    no way!\n{{CHOICE}}"))

    # ---- 4. text table ----
    def silver(hint):
        return hex_bytes(enc("Did you find the silver arrows" + (" %s?" % hint.replace("Ganon's", "my"))))

    prize_locs = [n for n, e in locations.items() if "prize_addresses" in e]
    text = {
        "start": 0xE0000,
        "size": Text.TextTable.SIZE,
        "order": list(tt._text.keys()),
        "static": {k: hex_bytes(v) for k, v in tt._text.items() if k not in DYNAMIC_TEXT or
                   (k == "zora_tells_cost" and not w2.options.scams.gives_king_zora_hint) or
                   (k == "bottle_vendor_choice" and not w2.options.scams.gives_bottle_merchant_hint)},
        "silver_by_location": {n: silver(e["hint"]) for n, e in locations.items()},
        "silver_none": hex_bytes(enc("Did you find the silver arrows?\nI think not!")),
        "bomb_shop": {f"{a}|{b}": hex_bytes(enc("Big Bomb?\nMy supply is blocked until you clear %s and %s." % (
            locations[a]["hint"], locations[b]["hint"]))) for a in prize_locs for b in prize_locs if a != b},
        "sahasrahla": {n: hex_bytes(enc("I lost my family heirloom in %s" % locations[n]["hint"])) for n in prize_locs},
    }

    # ---- 5. credits ----
    credits = captured["credits"]
    scenes = {}
    for scene in credits.scene_order:
        parts = credits.credit_scenes[scene]
        scenes[scene] = {"static": hex_bytes(b"".join(bytes(p.as_bytes()) for p in parts))}
    for scene, (loc_name, table_attr) in DYNAMIC_CREDITS.items():
        parts = credits.credit_scenes[scene]
        table = getattr(w2, table_attr)
        by_code = {}  # AP looks these up by item code, whichever game the item is from
        for code, line in table.items():
            saved = parts[0].text
            parts[0].text = line[:32]
            by_code[str(code)] = hex_bytes(b"".join(bytes(p.as_bytes()) for p in parts))
            parts[0].text = saved
        if scene == "pedestal":  # AP's fixed fallback for the pedestal scene
            saved = parts[0].text
            parts[0].text = "and the Unknown Item"
            scenes[scene]["static"] = hex_bytes(b"".join(bytes(p.as_bytes()) for p in parts))
            parts[0].text = saved
        scenes[scene]["location"] = loc_name
        scenes[scene]["by_code"] = by_code

    out = {
        "format": 1,
        "game": "A Link to the Past",
        "source_md5": "03a63945398191337e896e5771f77173",
        "rom_size": len(rom_a),
        "options": options,
        "locations": locations,
        "items": items,
        "text": text,
        "credits": {"data_address": 0x181500, "pointers_address": 0x76CC0,
                    "order": credits.scene_order, "scenes": scenes},
        "title_code_address": 0x180215,
        "player_names_address": 0x195FFC,
        "rom_player_limit": Rom.ROM_PLAYER_LIMIT,
        "foreign_item_code": 0x6B,  # get_nonnative_item_sprite: power star
        # rom.name: 'AP<version>_<player>_<seed>' (21 bytes)
        "rom_name_prefix": f"AP{w2.world_version.as_simple_string().replace('.', '')[0:3]}_",
        "rom_name_seed": f"{mw.seed:11}",
        "text_encoder": {
            "char_map": Text.RawMBTextMapper.char_map,
            "kanji": Text.RawMBTextMapper.kanji,
            "alpha_offset": Text.RawMBTextMapper.alpha_offset,
            "number_offset": Text.RawMBTextMapper.number_offset,
            "special_commands": Text.MultiByteCoreTextMapper.special_commands,
            # encode(s) must equal AP's CompressedTextMapper.convert(s) for these
            "tests": {t: hex_bytes(enc(t)) for t in TEXT_TESTS + [it.replace("_", " ") + " for FireRed!" for it in sorted(w2.item_name_to_id)[:60]]},
        },
        "conditions": conditions,
        # What the play session needs (mirrors AP's SNI client, Client.py). Addresses
        # are offsets into the save data in WRAM (SNI 0xF5F000 = SNES $7E:F000).
        "client": {
            "wram_base": 0x7E0000,
            "savedata": 0xF000,
            "game_mode": 0x10,
            "ingame_modes": sorted(Client.INGAME_MODES),
            "endgame_modes": sorted(Client.ENDGAME_MODES),
            "game_end": 0x443,
            "recv_progress": 0x4D0,
            "recv_item": 0x4D2,
            "recv_player": 0x4D3,
            "room_id": 0x4D4,
            "room_data": 0x4D6,
            "rom_player_limit": Rom.ROM_PLAYER_LIMIT,
            "uw": {n: list(v) for n, v in Client.location_table_uw.items()},
            "npc": Client.location_table_npc,
            "ow": Client.location_table_ow,
            "misc": {n: list(v) for n, v in Client.location_table_misc.items()},
        },
    }
    (out_dir / "patch.json").write_text(json.dumps(out, indent=1, ensure_ascii=False))
    print(f"wrote {out_dir}: {len(locations)} locations, {len(text['order'])} text messages")


TEXT_TESTS = [
    "Hookshot for FireRed!", "HM01 Cut for ALttP!", "You got 500 rupees to buy Old Rod for FireRed\n  ≥ Duh\n    Oh carp\n{CHOICE}",
    "I gots Poke Flute for FireRed\nYous gots 100 rupees?\n  ≥ I want\n    no way!\n{CHOICE}",
    "A very long item name that will not fit on one line for SomePlayerName!", "Pokémon Mansion Key 1 2 3 9 0",
    "Rare Candy x10 for FireRed!", "Super-Long_Word_Without_Spaces_Here for Me!", "{PAGEBREAK}", "Line one\n{PAGEBREAK}\nLine two",
]


def hex_bytes(b) -> str:
    return bytes(b).hex()


if __name__ == "__main__":
    main()
