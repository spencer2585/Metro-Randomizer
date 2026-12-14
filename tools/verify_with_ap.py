"""
Check spoilers from our generator (one game or several) using AP's own
multiworld engine.

Each of our games becomes one AP "player". Items are placed exactly as the
spoiler says (including another game's items), then AP is asked whether every
game is beatable and every location reachable (per each game's accessibility).

    python verify_with_ap.py games.json spoiler1.json [spoiler2.json ...]

games.json lists our games (paths relative to the json file), e.g. verify_games.json:
[{"id": "frlg", "ap_name": "Pokemon FireRed and LeafGreen", "options": "../modules/pokemon_frlg/firered/options.json"}, ...]
Only the games a spoiler uses are put into AP's multiworld.
"""

import json
import sys
from pathlib import Path


def main() -> None:
    games_file = Path(sys.argv[1])
    all_games = {g["id"]: g for g in json.loads(games_file.read_text())}
    paths = sys.argv[2:]

    from BaseClasses import CollectionState, ItemClassification
    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld

    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances")

    failures = 0
    for path in paths:
        spoiler = json.loads(Path(path).read_text())
        games = [all_games[g] for g in spoiler["games"]]
        types = [AutoWorldRegister.world_types[g["ap_name"]] for g in games]
        opts = [json.loads((games_file.parent / g["options"]).read_text()) for g in games]
        player_of = {g["id"]: i + 1 for i, g in enumerate(games)}
        mw = setup_multiworld(types, steps, seed=1, options=opts)
        for p in spoiler["placements"]:
            owner = player_of[p["item_game"]]
            item = mw.worlds[owner].create_item(p["item"])
            if p["progression"]:
                item.classification |= ItemClassification.progression
            elif item.advancement and p["item"] in ("Boss Heart Container", "Piece of Heart"):
                item.classification = ItemClassification.filler  # only some copies are progression
            loc = mw.get_location(p["location"], player_of[p["game"]])
            if loc.item is not None and loc.locked:
                # The world locked it in place itself (e.g. SoH's vanilla songs): must match.
                if loc.item.name != p["item"]:
                    print(f"  {p['location']}: world locked {loc.item.name}, spoiler says {p['item']}")
                continue
            loc.place_locked_item(item)

        state = CollectionState(mw)
        state.sweep_for_advancements()
        beaten = {g["id"]: mw.has_beaten_game(state, player_of[g["id"]]) for g in games}
        problems = []
        for g in games:
            pl = player_of[g["id"]]
            full = mw.worlds[pl].options.accessibility.value == 0
            for loc in mw.get_locations(pl):
                if loc.address is None or loc.can_reach(state):
                    continue
                if full or (loc.item and loc.item.advancement):
                    problems.append(f"{g['id']}:{loc.name}")
        ok = all(beaten.values()) and not problems
        failures += not ok
        print(f"{Path(path).name}: beaten={beaten} unreachable={len(problems)}" + ("" if ok else f" e.g. {problems[:3]}"))
    print(f"\n{len(paths) - failures}/{len(paths)} seeds verified by AP")
    sys.exit(1 if failures else 0)


if __name__ == "__main__":
    main()
