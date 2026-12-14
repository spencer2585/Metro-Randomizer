"""
Sanity-check an exported logic file with a tiny reference evaluator.

Gives the player every item in the pool (plus precollected items), sweeps
regions/events to a fixed point, and reports what's unreachable. With the full
pool everything should be reachable; if not, either the export or our reading of
a rule primitive is wrong. This evaluator is also the spec the Rust generator's
rule engine must match.

    python check_logic.py frlg.json
"""

import json
import sys
from collections import Counter


def evaluate(rule, items: Counter, regions: set, flags: dict) -> bool:
    k = rule["rule"]
    if k == "True_":
        return True
    if k == "False_":
        return False
    if k == "Has":
        return items[rule["item_name"]] >= rule.get("count", 1)
    if k == "HasAll":
        return all(items[n] >= 1 for n in rule["item_names"])
    if k == "HasAny":
        return any(items[n] >= 1 for n in rule["item_names"])
    if k == "HasAllCounts":
        return all(items[n] >= c for n, c in rule["item_counts"].items())
    if k == "HasAnyCount":
        return any(items[n] >= c for n, c in rule["item_counts"].items())
    if k == "HasFromList":  # total count across the list
        return sum(items[n] for n in rule["item_names"]) >= rule["count"]
    if k in ("HasFromListUnique", "HasGroupUnique"):  # distinct items from the list
        return sum(1 for n in rule["item_names"] if items[n] >= 1) >= rule["count"]
    if k == "HasGroup":
        return sum(items[n] for n in rule["item_names"]) >= rule["count"]
    if k == "CountGroups":  # distinct groups satisfied by any member
        return sum(1 for g in rule["groups"] if any(items[n] >= 1 for n in g)) >= rule["count"]
    if k == "And":
        return all(evaluate(c, items, regions, flags) for c in rule["children"])
    if k == "Or":
        return any(evaluate(c, items, regions, flags) for c in rule["children"])
    if k == "AtLeast":
        return sum(evaluate(c, items, regions, flags) for c in rule["children"]) >= rule["count"]
    if k == "Not":
        return not evaluate(rule["child"], items, regions, flags)
    if k == "Flag":
        return flags.get(rule["name"], False)
    if k == "CanReachRegion":
        return rule["region_name"] in regions
    raise ValueError(f"unknown rule {k}: {rule}")


def is_progression(data, name: str) -> bool:
    cls = data.setdefault("_class", {i["name"]: i["classification"] for i in data["items"]})
    return cls.get(name, "progression") == "progression"  # names not in the item table are events


def collect(data, items: Counter, name: str, progression: bool = True):
    """Add one copy of an item. Like AP's CollectionState, non-progression copies add
    nothing. Items listed in collect_effects add what their list says for that copy
    (progressive items, implied items) instead of themselves."""
    if not progression:
        return
    effects = data.get("collect_effects", {}).get(name)
    if effects is None:
        items[name] += 1
        return
    k = items[("#copies", name)]
    items[("#copies", name)] += 1
    if k < len(effects):
        for n in effects[k]:
            items[n] += 1


def sweep(data, items: Counter, flags: dict):
    """Expand reachable regions and collect event items until nothing changes."""
    exits = {r["name"]: r["exits"] for r in data["regions"]}
    locs_by_region = {}
    for loc in data["locations"]:
        locs_by_region.setdefault(loc["region"], []).append(loc)
    reached = {data["start_region"]}
    got_events = set()
    changed = True
    while changed:
        changed = False
        for region in list(reached):
            for e in exits.get(region, []):
                if e["to"] and e["to"] not in reached and evaluate(e["rule"], items, reached, flags):
                    reached.add(e["to"])
                    changed = True
            for loc in locs_by_region.get(region, []):
                # Events, and items the world locks in place (e.g. SoH's unshuffled songs)
                fixed = loc.get("event_item") if loc["id"] is None else loc.get("locked_item")
                if fixed and loc["name"] not in got_events and evaluate(loc["rule"], items, reached, flags):
                    got_events.add(loc["name"])
                    collect(data, items, fixed, True if loc["id"] is None else is_progression(data, fixed))
                    changed = True
    return reached


def main():
    data = json.load(open(sys.argv[1]))
    items = Counter()
    for p in data["pool"]:
        for _ in range(p["count"]):
            collect(data, items, p["name"], p["classification"] == "progression")
    for name in data["precollected"] + data.get("prefill_items", []):
        collect(data, items, name, is_progression(data, name))
    flags = {"entrances_randomized": False}

    reached = sweep(data, items, flags)
    real = [l for l in data["locations"] if l["id"] is not None]
    unreachable = [l["name"] for l in real if l["region"] not in reached
                   or not evaluate(l["rule"], items, reached, flags)]
    all_regions = {r["name"] for r in data["regions"]}
    print(f"regions reached: {len(reached)}/{len(all_regions)}")
    print(f"item locations reachable with full pool: {len(real) - len(unreachable)}/{len(real)}")
    print(f"goal: {evaluate(data['completion'], items, reached, flags)}")
    for n in unreachable[:20]:
        print("  unreachable:", n)

    # Nothing at all: what does a fresh save reach?
    start = Counter()
    for name in data["precollected"]:
        collect(data, start, name, is_progression(data, name))
    r0 = sweep(data, start, flags)
    n0 = sum(1 for l in real if l["region"] in r0 and evaluate(l["rule"], start, r0, flags))
    print(f"reachable with no items (sphere 0): {n0} locations, {len(r0)} regions")


if __name__ == "__main__":
    main()
