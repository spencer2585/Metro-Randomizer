"""
Check an Emerald ROM our Rust patcher built for a run against the ROM AP builds
for the same multiworld (each of our games = one AP player, slot names = our game
ids, in spoiler order). Must be byte-identical.

    python verify_emerald_rom.py games.json spoiler.json emerald.gba ours.gba

games.json: as for verify_with_ap.py (verify_games.json). Level scaling and the
trainer level % have no AP equivalent in Emerald, so check ROMs built without them.
"""

import json
import sys
import tempfile
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from verify_roms import apply_tokens  # noqa: E402


def main() -> None:
    games_file = Path(sys.argv[1])
    all_games = {g["id"]: g for g in json.loads(games_file.read_text())}
    spoiler = json.loads(Path(sys.argv[2]).read_text())
    base, ours = Path(sys.argv[3]).read_bytes(), Path(sys.argv[4]).read_bytes()

    import bsdiff4
    import pkgutil
    from BaseClasses import ItemClassification
    from worlds.AutoWorld import AutoWorldRegister
    from worlds import AutoWorld
    from test.general import setup_multiworld

    games = [all_games[g] for g in spoiler["games"]]
    opts = [json.loads((games_file.parent / g["options"]).read_text()) for g in games]
    types = [AutoWorldRegister.world_types[g["ap_name"]] for g in games]
    pl = {g["id"]: i + 1 for i, g in enumerate(games)}
    me = pl["emerald"]
    # Emerald's random state as player 1 of a one-game seed 1 (what the preset was
    # exported with), so the option-dependent random bits match.
    em_opts = opts[me - 1]
    state = setup_multiworld(types[me - 1], (), seed=1, options=em_opts).worlds[1].random.getstate()
    mw = setup_multiworld(types, (), seed=1, options=opts)
    mw.worlds[me].random.setstate(state)
    for step in ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances",
                 "generate_basic"):
        AutoWorld.call_all(mw, step)
    for g, p in pl.items():
        mw.player_name[p] = g

    for p in spoiler["placements"]:
        item = mw.worlds[pl[p["item_game"]]].create_item(p["item"])
        if p["progression"]:
            item.classification |= ItemClassification.progression
        loc = mw.get_location(p["location"], pl[p["game"]])
        if loc.item is not None and loc.locked:
            continue
        loc.place_locked_item(item)

    w = mw.worlds[me]
    with tempfile.TemporaryDirectory() as tmp:
        w.generate_output(tmp)
        with zipfile.ZipFile(next(Path(tmp).glob("*.apemerald"))) as z:
            tokens = z.read("token_data.bin")
    theirs = bytearray(bsdiff4.patch(base, pkgutil.get_data("worlds.pokemon_emerald", "data/base_patch.bsdiff4")))
    apply_tokens(theirs, tokens)
    diffs = [i for i in range(min(len(theirs), len(ours))) if theirs[i] != ours[i]]
    same = not diffs and len(theirs) == len(ours)
    foreign = sum(1 for p in spoiler["placements"] if p["game"] == "emerald" and p["item_game"] != "emerald")
    print(f"Emerald ({foreign} other-game items): " +
          ("identical to AP" if same else f"DIFFERENT, {len(diffs)} bytes, e.g. {[hex(d) for d in diffs[:8]]}"))
    print("PASS" if same else "FAIL")
    sys.exit(0 if same else 1)


if __name__ == "__main__":
    main()
