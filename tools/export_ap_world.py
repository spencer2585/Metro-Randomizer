"""
Export an Archipelago world's logic to JSON for the ER randomizer.

Runs AP's own world code (generate_early -> create_regions -> create_items ->
set_rules -> connect_entrances) for one player with the given options, then walks
the resulting regions/entrances/locations and writes them out, with every access
rule converted to plain JSON.

Only works for worlds whose rules use AP's rule_builder (e.g. Pokemon FRLG).
Lambda-based rules (e.g. ALttP) are reported as "unsupported" and need porting.

Development tool only: the app never runs Python.

Usage (from an Archipelago 0.6.8 checkout, Python 3.11+):
    python export_ap_world.py "Pokemon FireRed and LeafGreen" out.json [options.json]
"""

import dataclasses
import json
import sys
sys.path.insert(0, str(__import__('pathlib').Path(__file__).parent))
from collections import Counter
from pathlib import Path


def main() -> None:
    game, out_path = sys.argv[1], Path(sys.argv[2])
    option_overrides = json.loads(Path(sys.argv[3]).read_text()) if len(sys.argv) > 3 else {}

    # Import AP lazily so `--help`-style failures are quick.
    from worlds.AutoWorld import AutoWorldRegister
    from rule_builder.rules import Rule
    from test.general import setup_multiworld

    world_type = AutoWorldRegister.world_types[game]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances")
    mw = setup_multiworld(world_type, steps, seed=1, options=option_overrides)
    player = 1
    world = mw.worlds[player]

    unsupported = Counter()
    lowerers = LOWERERS.get(game, {})

    # For lambda rules: explore their branches (see ap_trace.py). Needs the most of
    # each item a player could ever hold.
    from BaseClasses import CollectionState
    from ap_trace import trace_rule, TooManyPaths
    # Every item object this player can ever hold. Classification is per copy:
    # e.g. ALttP marks just one Boss Heart Container as progression.
    from BaseClasses import ItemClassification
    supply_items = [i for i in mw.itempool if i.player == player]
    supply_items += list(mw.precollected_items[player])
    supply_items += [l.item for l in mw.get_locations(player) if l.item is not None and l.item.player == player]
    if hasattr(world, "get_pre_fill_items"):
        supply_items += list(world.get_pre_fill_items())
    supply = Counter(i.name for i in supply_items)
    prog_supply = Counter(i.name for i in supply_items if i.advancement)

    # What collecting each copy of an item actually adds to the state. Worlds can
    # override World.collect: ALttP turns "Progressive Glove" into Power Glove then
    # Titans Mitts; FRLG adds "Teach Cut" etc. for each Pokemon that can use the HM.
    # We find out by collecting copies one at a time on an empty state.
    import copy as _copy
    sample_of = {}
    for it in supply_items:
        sample_of.setdefault(it.name, it)
    collect_effects = {}
    for name, n in sorted(supply.items()):
        state = CollectionState(mw)
        state.prog_items[player].clear()
        before = Counter()
        effects = []
        for _ in range(n):
            dup = _copy.copy(sample_of[name])  # events can't be made with create_item
            dup.classification |= ItemClassification.progression  # see what it would add
            state.collect(dup, True)
            now = Counter({k: v for k, v in state.prog_items[player].items() if v})
            diff = now - before
            effects.append(sorted(diff.elements()))
            before = now
        if all(not e for e in effects):
            collect_effects[name] = []  # not progression: AP's state ignores it entirely
        elif any(e != [name] for e in effects):
            collect_effects[name] = effects
    # Most of each item the state can ever show (only progression copies count).
    maxima = Counter()
    for name, n in prog_supply.items():
        if name in collect_effects:
            for e in collect_effects[name][:n]:
                maxima.update(e)
        else:
            maxima[name] += n
    traced = {"count": 0}

    def rule_json(rule) -> dict:
        """Convert a resolved rule_builder rule (or AP's default always-true rule) to JSON."""
        if isinstance(rule, Rule.Resolved):
            kind = type(rule).__qualname__.removesuffix(".Resolved")
            if kind == "CanReachEntrance":
                # Reaching an entrance = reaching its region + its own rule. Spelled out
                # so the rule doesn't depend on where (door shuffle) the entrance leads.
                ent = mw.get_entrance(rule.entrance_name, player)
                return {"rule": "And", "children": [
                    {"rule": "CanReachRegion", "region_name": ent.parent_region.name},
                    rule_json(ent.access_rule),
                ]}
            if kind in lowerers:
                # A game-specific rule that evaluates Python at check time: rewrite it
                # into standard primitives using the world's data.
                return lowerers[kind](rule, world, rule_json)
            node = {"rule": kind}
            for f in dataclasses.fields(rule):
                if f.name in ("player", "caching_enabled"):
                    continue
                node[f.name] = value_json(getattr(rule, f.name))
            if kind in ("HasAllCounts", "HasAnyCount") and isinstance(node.get("item_counts"), list):
                # Resolved form stores (name, count) pairs; write them as a map.
                node["item_counts"] = {name: count for name, count in node["item_counts"]}
            return node
        # Plain callables (lambdas, functions): explore their branches.
        name = getattr(rule, "__qualname__", repr(rule))
        try:
            traced["count"] += 1
            return trace_rule(rule, mw, player, maxima, CollectionState)
        except TooManyPaths as e:
            unsupported[f"{name} (too many branches: {e})"] += 1
        except Exception as e:  # noqa: BLE001 - report and keep going
            unsupported[f"{name} ({type(e).__name__}: {e})"] += 1
        return {"rule": "UNSUPPORTED", "python": name}

    def value_json(v):
        if isinstance(v, Rule.Resolved):
            return rule_json(v)
        if isinstance(v, (tuple, list)):
            return [value_json(x) for x in v]
        if isinstance(v, (set, frozenset)):
            return sorted(value_json(x) for x in v)
        if isinstance(v, dict):
            return {str(k): value_json(x) for k, x in v.items()}
        return v

    regions = []
    for region in mw.get_regions(player):
        regions.append({
            "name": region.name,
            "exits": [
                {
                    "name": e.name,
                    "to": e.connected_region.name if e.connected_region else None,
                    "rule": rule_json(e.access_rule),
                }
                for e in region.exits
            ],
            "locations": [loc.name for loc in region.locations],
        })

    locations = []
    for loc in mw.get_locations(player):
        entry = {
            "name": loc.name,
            "id": loc.address,  # None = event location
            "region": loc.parent_region.name,
            "rule": rule_json(loc.access_rule),
        }
        if loc.item is not None:
            # Events always carry their item; real locations can be pre-filled (locked) by the world.
            entry["event_item" if loc.address is None else "locked_item"] = loc.item.name
        elif loc.address is not None:
            # Fill restrictions (AP's item_rule), e.g. ALttP's dungeon items stay in their dungeon.
            bad = sorted(n for n, it in sample_of.items() if not loc.item_rule(it))
            if bad:
                good = sorted(n for n in sample_of if n not in bad)
                if len(good) < len(bad):
                    entry["allowed_items"] = good
                else:
                    entry["forbidden_items"] = bad
        locations.append(entry)

    pool = Counter((item.name, _class(item)) for item in mw.itempool if item.player == player)
    pool_json = [{"name": n, "classification": c, "count": k} for (n, c), k in sorted(pool.items())]
    items = []
    for name, item_id in sorted(world.item_name_to_id.items(), key=lambda kv: kv[1]):
        sample = world.create_item(name)
        items.append({"name": name, "id": item_id, "classification": _class(sample)})

    options = {}
    for key in world.options_dataclass.type_hints:
        value = getattr(world.options, key).value
        try:
            json.dumps(value)
        except TypeError:
            value = sorted(value) if isinstance(value, (set, frozenset)) else repr(value)
        options[key] = value

    completion = mw.completion_condition[player]
    out = {
        "format": 2,
        "game": game,
        "world_version": getattr(world, "world_version", None) and str(world.world_version),
        "options": options,
        "start_region": mw.get_region(world.origin_region_name, player).name,
        "completion": rule_json(completion),
        "precollected": [i.name for i in mw.precollected_items[player]],
        # Items the world places itself before the main fill (outside the pool).
        "prefill_items": PREFILL[game](world) if game in PREFILL else
                         [i.name for i in world.get_pre_fill_items()] if hasattr(world, "get_pre_fill_items") else [],
        # Items whose collection isn't just "+1 of itself": copy i (0-based) adds the
        # i-th list. Copies past the end add nothing. (See collect_effects above.)
        "collect_effects": collect_effects,
        "regions": regions,
        "locations": locations,
        "items": items,
        # What the fill places, per (name, classification).
        "pool": pool_json,
        # Items that may only go in these locations (e.g. ALttP dungeon items, prizes).
        "item_locations": PLACEMENT.get(game, lambda w: {})(world),
    }
    if game in POSTPROCESS:
        out = POSTPROCESS[game](out)
        regions = out["regions"]
    out_path.write_text(json.dumps(out, indent=1, ensure_ascii=False))

    n_ent = sum(len(r["exits"]) for r in regions)
    print(f"{game}: {len(regions)} regions, {n_ent} entrances, {len(locations)} locations "
          f"({sum(1 for l in locations if l['id'] is None)} events), {len(items)} item types, "
          f"{sum(pool.values())} items in pool, {len(collect_effects)} with collect effects")
    if traced["count"]:
        print(f"traced {traced['count']} Python rules into data")
    if unsupported:
        print(f"UNSUPPORTED rules ({sum(unsupported.values())}):")
        for name, n in unsupported.most_common(15):
            print(f"  {n:5d}  {name}")
    print(f"wrote {out_path}")


def _class(item) -> str:
    c = item.classification
    if c & 0b0001:  # progression
        return "progression"
    if c & 0b0010:
        return "useful"
    if c & 0b0100:
        return "trap"
    return "filler"


# ---------------------------------------------------------------------------
# Game-specific rules whose logic lives in Python `_evaluate` methods, rewritten
# into standard primitives (or into a named flag our generator decides).

def _frlg_evolution(rule, world, *_):
    names = world.logic.evolution_state_item_names_lookup[rule.pokemon]
    return {"rule": "HasAny", "item_names": sorted(names)}


def _frlg_n_pokemon(rule, world, *_):
    # "Has at least N species", where each species can be satisfied by any of several item names.
    groups = [sorted(g) for g in world.logic.oaks_aides_species_item_names]
    return {"rule": "CountGroups", "count": rule.count, "groups": groups}


def _frlg_not_randomizing_entrances(rule, world, *_):
    # True only while this game's entrances are vanilla. Our generator decides
    # (cross-game ER may shuffle FRLG's entrances even if FRLG's own options don't).
    return {"rule": "Not", "child": {"rule": "Flag", "name": "entrances_randomized"}}


def _alttp_item_locations(world):
    """ALttP's pre_fill puts prizes on the boss prize spots, and with
    original_dungeon shuffle each dungeon's own items stay inside it."""
    out = {}
    prizes = sorted(l.name for l in world.get_locations() if l.name.endswith(" - Prize") and l.address is not None)
    for p in ("Red Pendant", "Blue Pendant", "Green Pendant") + tuple(f"Crystal {i}" for i in range(1, 8)):
        out[p] = prizes
    for dungeon in world.dungeons.values():
        locs = sorted(l.name for r in dungeon.regions for l in r.locations if l.address is not None
                      and not l.name.endswith(" - Prize"))
        for item in dungeon.all_items:
            if item.name in world.dungeon_local_item_names:
                out[item.name] = locs
    return out


PLACEMENT = {"A Link to the Past": _alttp_item_locations}


# ---------------------------------------------------------------------------
# Ship of Harkinian (OoT)

def _soh_age(age):
    """IsChild/IsAdult(region): a marker the age split below resolves."""
    def lower(rule, world, *_):
        return {"rule": "SohAge", "age": age, "region": str(rule.parent_region)}
    return lower


def _soh_can_afford(rule, world, *_):
    """The wallet a shop slot's price needs (prices come from the export seed;
    the run's SoH seed file must use the same ones)."""
    from worlds.oot_soh.LogicHelpers import get_wallet_for_shop_slot
    from worlds.oot_soh.Items import progressive_items
    from worlds.oot_soh.Enums import Items
    wallet = get_wallet_for_shop_slot(rule.location, world)[0]
    n = [str(w) for w in progressive_items[Items.PROGRESSIVE_WALLET]].index(str(wallet)) + 1
    return {"rule": "Has", "item_name": str(Items.PROGRESSIVE_WALLET), "count": n}


def _soh_hearts(rule, world, *_):
    """Hearts = starting hearts + Heart Containers + (Pieces of Heart) / 4."""
    from worlds.oot_soh.Enums import Items
    need = rule.amount - world.options.starting_hearts.value
    if need <= 0:
        return {"rule": "True_"}
    pieces = [str(Items.PIECE_OF_HEART), str(Items.PIECE_OF_HEART_WINNER)]
    return {"rule": "Or", "children": [
        {"rule": "And", "children": [
            {"rule": "Has", "item_name": str(Items.HEART_CONTAINER), "count": k} if k else {"rule": "True_"},
            {"rule": "HasFromList", "item_names": pieces, "count": 4 * (need - k)} if need - k else {"rule": "True_"},
        ]}
        for k in range(need + 1)
    ]}


def _soh_wrapped(rule, world, rule_json):
    return rule_json(rule.child)


def soh_split_ages(out):
    """OoT logic depends on Link's age: AP sweeps the regions once as child and
    once as adult, and "is child/adult" in a rule means "the sweep's age" (exits)
    or "this location's region, reached as that age" (locations: AP tries both
    ages). Our engine has no age, so every region becomes two: "<name> [child]"
    and "<name> [adult]", with the exit rules simplified for that age and exits
    leading to the same age's copy. The plain region stays, reached from either
    copy, and holds the locations; a location's rule becomes "(reach the child
    copy and the rule as child) or (reach the adult copy and the rule as adult)".
    Both ages start from the start region."""
    AGES = ("child", "adult")

    def simplify(node):
        if not isinstance(node, dict):
            return node
        kind = node.get("rule")
        if kind in ("And", "Or"):
            kids = [simplify(c) for c in node["children"]]
            absorb, ident = ("False_", "True_") if kind == "And" else ("True_", "False_")
            if any(k.get("rule") == absorb for k in kids):
                return {"rule": absorb}
            kids = [k for k in kids if k.get("rule") != ident]
            if not kids:
                return {"rule": ident}
            return kids[0] if len(kids) == 1 else {"rule": kind, "children": kids}
        if kind == "Not":
            c = simplify(node["child"])
            if c.get("rule") in ("True_", "False_"):
                return {"rule": "False_" if c["rule"] == "True_" else "True_"}
            return {"rule": "Not", "child": c}
        return {k: simplify(v) if isinstance(v, dict) else v for k, v in node.items()}

    def at_age(node, age):
        if isinstance(node, list):
            return [at_age(x, age) for x in node]
        if not isinstance(node, dict):
            return node
        if node.get("rule") == "SohAge":
            return {"rule": "True_" if node["age"] == age else "False_"}
        return {k: at_age(v, age) for k, v in node.items()}

    tag = lambda name, age: f"{name} [{age}]"
    regions = []
    for r in out["regions"]:
        for age in AGES:
            exits = []
            for e in r["exits"]:
                rule = simplify(at_age(e["rule"], age))
                if rule.get("rule") == "False_":
                    continue
                exits.append({"name": tag(e["name"], age), "to": e["to"] and tag(e["to"], age), "rule": rule})
            exits.append({"name": f"{tag(r['name'], age)} -> {r['name']}", "to": r["name"], "rule": {"rule": "True_"}})
            regions.append({"name": tag(r["name"], age), "exits": exits, "locations": []})
        regions.append({"name": r["name"], "exits": [], "locations": r["locations"]})
    start = out["start_region"]
    regions.insert(0, {"name": "Start", "exits": [
        {"name": f"Start -> {tag(start, a)}", "to": tag(start, a), "rule": {"rule": "True_"}} for a in AGES
    ], "locations": []})
    for loc in out["locations"]:
        loc["rule"] = simplify({"rule": "Or", "children": [
            {"rule": "And", "children": [
                {"rule": "CanReachRegion", "region_name": tag(loc["region"], a)},
                at_age(loc["rule"], a),
            ]} for a in AGES
        ]})
    out["completion"] = simplify({"rule": "Or", "children": [at_age(out["completion"], a) for a in AGES]})
    out["regions"] = regions
    out["start_region"] = "Start"
    out["age_split"] = True
    return out


def _soh_prefill(world):
    """What SoH's pre_fill actually places (rewards, songs, keys/maps by their
    shuffle setting). Its get_pre_fill_items also lists the vanilla shop items,
    which are events at the shops and never placed: leave those out."""
    return [str(i) for i in _soh_prefill_sets(world)[0]]


def _soh_prefill_sets(world):
    from worlds.oot_soh.DungeonRewardShuffle import get_pre_fill_rewards, dungeon_reward_item_mapping
    from worlds.oot_soh.SongShuffle import get_prefill_songs, song_vanilla_locations, dungeon_reward_song_locations
    from worlds.oot_soh.KeyShuffle import get_own_dungeon_prefill_items, get_dungeon_item_prefill_items
    from worlds.oot_soh.Locations import location_data_table
    real = [l.name for l in world.get_locations() if l.address is not None and not l.locked]
    dungeon_of = {n: location_data_table[n].dungeon_tag for n in real if n in location_data_table}
    items, where = [], {}

    def add(item_list, locs):
        for it in item_list:
            items.append(it)
            where[str(it)] = sorted(set(where.get(str(it), [])) | {str(l) for l in locs if str(l) in real})

    add(get_pre_fill_rewards(world), dungeon_reward_item_mapping.keys())
    songs = get_prefill_songs(world)
    add(songs, song_vanilla_locations.keys() if world.options.shuffle_songs == "song_locations" else dungeon_reward_song_locations)
    for dungeon, its in get_own_dungeon_prefill_items(world).items():
        add(its, [n for n, d in dungeon_of.items() if d == dungeon])
    add(get_dungeon_item_prefill_items(world, False), [n for n, d in dungeon_of.items() if d is not None])
    add(get_dungeon_item_prefill_items(world, True), [n for n, d in dungeon_of.items() if d is None])
    return items, where


PREFILL = {"Ship of Harkinian": _soh_prefill}
PLACEMENT["Ship of Harkinian"] = lambda world: _soh_prefill_sets(world)[1]

# Doors AP's logic leaves open because nothing behind them is ever a check, but which
# the game blocks: with door shuffle they lead somewhere, so they need the real rule.
# Exit name -> rule (both directions of a door, since arriving puts you on the same tile).
EMERALD_BLOCKED_DOORS = {
    # Wanda's boyfriend stands on the tile in front of the door (Route116 object at
    # 38,9) until the Devon Goods are recovered from the Aqua grunt in Rusturf Tunnel,
    # then stands aside (Route116_EventScript_SetWandasBoyfriendPos).
    "MAP_ROUTE116:1/MAP_ROUTE116_TUNNELERS_REST_HOUSE:0": "EVENT_RECOVER_DEVON_GOODS",
    "MAP_ROUTE116_TUNNELERS_REST_HOUSE:0,1/MAP_ROUTE116:1": "EVENT_RECOVER_DEVON_GOODS",
}


def emerald_blocked_doors(out):
    found = set()
    for r in out["regions"]:
        for e in r["exits"]:
            if e["name"] in EMERALD_BLOCKED_DOORS:
                e["rule"] = {"rule": "And", "children": [
                    e["rule"], {"rule": "Has", "item_name": EMERALD_BLOCKED_DOORS[e["name"]], "count": 1}]}
                found.add(e["name"])
    missing = set(EMERALD_BLOCKED_DOORS) - found
    if missing:
        raise SystemExit(f"blocked doors not in the export: {sorted(missing)}")
    return out


POSTPROCESS = {"Ship of Harkinian": soh_split_ages, "Pokemon Emerald": emerald_blocked_doors}

LOWERERS = {
    "Pokemon FireRed and LeafGreen": {
        "HasPokemonForEvolution": _frlg_evolution,
        "HasNPokemon": _frlg_n_pokemon,
        "NotRandomizingEntrances": _frlg_not_randomizing_entrances,
    },
    "Ship of Harkinian": {
        "IsChild": _soh_age("child"),
        "IsAdult": _soh_age("adult"),
        "CanAffordSlot": _soh_can_afford,
        "HeartsAtLeast": _soh_hearts,
        "HasBottleCount": _soh_wrapped,
    },
}


def _is_default(rule) -> bool:
    try:
        return rule(None) is True
    except Exception:
        return False


if __name__ == "__main__":
    main()
