"""
Independent check of a door-shuffled seed (no AP: AP can't link doors between games).

Re-plays the seed with the reference evaluator from check_logic.py: starts in the
run's starting game with nothing, follows the shuffled doors, picks up whatever
the spoiler put at each reachable location, and repeats until nothing changes.
The seed passes if every game's goal is reached and, for full-accessibility
games, every location. Shares no code with the Rust generator.

    python check_door_seed.py spoiler.json frlg=<preset dir> alttp=<preset dir>
"""

import json
import sys
from collections import Counter
from pathlib import Path

from check_logic import collect, evaluate, is_progression


def main() -> None:
    spoiler = json.loads(Path(sys.argv[1]).read_text())
    presets = dict(a.split("=", 1) for a in sys.argv[2:])
    games = spoiler["games"]
    data = {g: json.loads((Path(presets[g]) / "logic.json").read_text()) for g in games}
    doors = {g: {d["name"]: d for d in json.loads((Path(presets[g]) / "doors.json").read_text())["doors"]} for g in games}
    drop = {g: json.loads((Path(presets[g]) / "doors.json").read_text()).get("drop_start_exits", []) for g in games}
    start = spoiler["start_game"]

    # Graph: (game, region) -> [(rule, (game, region))]
    exits = {}
    for g in games:
        for r in data[g]["regions"]:
            exits[(g, r["name"])] = {e["name"]: [e["rule"], (g, e["to"]) if e["to"] else None] for e in r["exits"]}
    for link in spoiler["doors"]:
        a = doors[link["from_game"]][link["from"]]
        b = doors[link["to_game"]][link["to"]]
        exits[(link["from_game"], a["outside"]["region"])][a["outside"]["exit"]][1] = (link["to_game"], b["outside"]["to"])
        ent = exits[(link["to_game"], b["inside"]["region"])].setdefault(b["inside"]["exit"], [{"rule": "True_"}, None])
        ent[1] = (link["from_game"], a["inside"]["to"])
    # Doors only: other games' starts are reached from inside them.
    for g in games:
        if g == start:
            continue
        s = data[g]["start_region"]
        for name in drop[g]:
            exits[(g, s)].pop(name, None)
        for d in doors[g].values():
            for landing in (d["outside"]["to"], d["inside"]["to"]):
                exits[(g, landing)][f"Visit {g}"] = [{"rule": "True_"}, (g, s)]

    items = {g: Counter() for g in games}
    for g in games:
        for name in data[g]["precollected"]:
            collect(data[g], items[g], name, is_progression(data[g], name))
    flags = {"entrances_randomized": True}
    placed = {(p["game"], p["location"]): p for p in spoiler["placements"]}
    locs = {}
    for g in games:
        for l in data[g]["locations"]:
            locs.setdefault((g, l["region"]), []).append(l)
    reached = {(start, data[start]["start_region"])}
    got = set()
    changed = True
    while changed:
        changed = False
        regions_of = {g: {r for (gg, r) in reached if gg == g} for g in games}
        for (g, region) in list(reached):
            for rule, to in exits.get((g, region), {}).values():
                if to and to not in reached and evaluate(rule, items[g], regions_of[g], flags):
                    reached.add(to)
                    regions_of[to[0]].add(to[1])
                    changed = True
            for l in locs.get((g, region), []):
                key = (g, l["name"])
                if key in got or not evaluate(l["rule"], items[g], regions_of[g], flags):
                    continue
                got.add(key)
                changed = True
                if l["id"] is None:
                    collect(data[g], items[g], l["event_item"])
                elif key in placed:
                    p = placed[key]
                    collect(data[p["item_game"]], items[p["item_game"]], p["item"], p["progression"])
                elif l.get("locked_item"):
                    collect(data[g], items[g], l["locked_item"])

    ok = True
    for g in games:
        regions_of = {r for (gg, r) in reached if gg == g}
        goal = evaluate(data[g]["completion"], items[g], regions_of, flags)
        real = [l for l in data[g]["locations"] if l["id"] is not None]
        missing = [l["name"] for l in real if (g, l["name"]) not in got]
        full = data[g]["options"].get("accessibility", 0) == 0
        good = goal and (not full or not missing)
        ok &= good
        print(f"{g}: goal {goal}, {len(real) - len(missing)}/{len(real)} locations"
              + (f", e.g. missing {missing[:3]}" if missing else ""))
    print("PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
