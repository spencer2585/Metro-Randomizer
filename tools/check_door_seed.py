"""
Independent check of a door-shuffled seed (no AP: AP can't link doors between games).

Re-plays the seed with the reference evaluator from check_logic.py: starts in the
run's starting game with nothing, follows the shuffled doors, picks up whatever
the spoiler put at each reachable location, and repeats until nothing changes.
The seed passes if every game's goal is reached and, for full-accessibility
games, every location. Shares no code with the Rust generator.

Games with round trips on (Super Metroid) only count a place if you can also get
back to where the run started from it, with what you have plus what you'd pick up
on the way (--no-round-trip turns this off, as the run option does).

    python check_door_seed.py spoiler.json frlg=<preset dir> alttp=<preset dir>
"""

import json
import sys
from collections import Counter
from pathlib import Path

from check_logic import collect, evaluate, is_progression


def main() -> None:
    args = [a for a in sys.argv[1:] if not a.startswith("--")]
    round_trip_on = "--no-round-trip" not in sys.argv
    spoiler = json.loads(Path(args[0]).read_text())
    presets = dict(a.split("=", 1) for a in args[1:])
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
    root = (start, data[start]["start_region"])
    homes = {root} | {to for _, to in exits[root].values() if to}
    strict = {g: round_trip_on and bool(data[g]["options"].get("round_trip")) for g in games}
    stay = {(g, r["name"]) for g in games for r in data[g]["regions"] if r.get("stay")}
    preds = {}
    for src, ex in exits.items():
        for rule, to in ex.values():
            if to:
                preds.setdefault(to, []).append((src, rule))

    def pick_up(key, l, items):
        g = key[0]
        if l["id"] is None:
            collect(data[g], items[g], l["event_item"])
        elif key in placed:
            p = placed[key]
            collect(data[p["item_game"]], items[p["item_game"]], p["item"], p["progression"])
        elif l.get("locked_item"):
            collect(data[g], items[g], l["locked_item"])

    def walk(starts, items, got, take):
        """Everywhere you can get to from `starts`; with `take`, picking up what's
        there as you go (into `items`/`got`, which the caller may pass as copies)."""
        reached = set(starts)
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
                if not take:
                    continue
                for l in locs.get((g, region), []):
                    key = (g, l["name"])
                    if key in got or not evaluate(l["rule"], items[g], regions_of[g], flags):
                        continue
                    got.add(key)
                    changed = True
                    pick_up(key, l, items)
        return reached

    got = set()
    while True:
        reached = walk({root}, items, set(), False)
        regions_of = {g: {r for (gg, r) in reached if gg == g} for g in games}
        new = []
        back = {}  # start region -> can get home from it (with a pocket)

        def returns(region):
            if region not in back:
                pocket_items = {g: Counter(c) for g, c in items.items()}
                back[region] = bool(walk({region}, pocket_items, set(got), True) & homes)
            return back[region]

        for (g, region) in reached:
            for l in locs.get((g, region), []):
                key = (g, l["name"])
                if key in got or not evaluate(l["rule"], items[g], regions_of[g], flags):
                    continue
                if strict[g]:
                    if (g, region) in stay:
                        froms = [src for src, rule in preds.get((g, region), [])
                                 if src in reached and evaluate(rule, items[src[0]], regions_of[src[0]], flags)]
                    else:
                        froms = [(g, region)]
                    if not any(returns(f) for f in froms):
                        continue
                new.append((key, l))
        if not new:
            break
        for key, l in new:
            got.add(key)
            pick_up(key, l, items)

    ok = True
    reached = walk({root}, items, set(), False)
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
