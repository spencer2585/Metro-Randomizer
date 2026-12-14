"""
Export what FireRed level scaling needs, for the ER randomizer: writes scaling.json
into a FRLG preset folder.

AP's level scaling (worlds/pokemon_frlg/level_scaling.py) works like this:
  - with level_scaling on, the world adds hidden event locations ("scaling
    locations") for every trainer group, wild encounter table and static
    Pokemon, each in the region where you meet it (logic.json must be exported
    with level_scaling on to have them);
  - each has a vanilla base level (lowest level in a trainer's party, highest in
    a wild table, a static Pokemon's level); all of them sorted low to high are
    the levels handed out;
  - after the fill, the spheres of the whole multiworld are walked; each
    sphere's scaling locations take the next levels off the list, in vanilla
    order within the sphere. Battle events (gym leaders, rival, ...) count as
    beaten only after their sphere.

We do the sphere walk in our generator (it knows our fill and door layout) and
the level writing in romgen. This file is the data for both: the scaling
locations with their vanilla levels and order, the battle events, and every ROM
address the levels go to (both ROM revisions). It also has every trainer's party,
for the "trainer levels %" setting (AP's modify_trainer_levels), which applies
to all trainers.

Usage (from an Archipelago checkout):
    python export_frlg_scaling.py <preset options.json> <preset dir>
"""

import ast
import inspect
import json
import sys
from pathlib import Path


def main() -> None:
    options = json.loads(Path(sys.argv[1]).read_text())
    out_dir = Path(sys.argv[2])
    options["level_scaling"] = 1

    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld
    from worlds.pokemon_frlg import level_scaling as ls_module
    from worlds.pokemon_frlg.data import data, LocationCategory, TRAINER_REMATCH_MAP, TrainerPokemonDataTypeEnum

    world_type = AutoWorldRegister.world_types["Pokemon FireRed and LeafGreen"]
    mw = setup_multiworld(world_type, ("generate_early", "create_regions"), seed=1, options=options)
    world = mw.worlds[1]
    version = world.options.game_version.current_key  # firered / leafgreen
    revs = {"rev0": version, "rev1": f"{version}_rev1"}

    # The battle events list is local to level_scaling(); read it from the source.
    battle_events = None
    for node in ast.walk(ast.parse(inspect.getsource(ls_module.level_scaling))):
        if isinstance(node, ast.Assign) and getattr(node.targets[0], "id", None) == "battle_events":
            battle_events = ast.literal_eval(node.value)
    assert battle_events, "couldn't find battle_events in level_scaling.py"

    cats = {
        LocationCategory.EVENT_TRAINER_SCALING: "trainer",
        LocationCategory.EVENT_WILD_POKEMON_SCALING: "wild",
        LocationCategory.EVENT_STATIC_POKEMON_SCALING: "static",
    }
    locations = {}
    for loc in world.get_locations():
        kind = cats.get(getattr(loc, "category", None))
        if kind is None:
            continue
        entry = {"kind": kind, "ids": list(loc.scaling_ids)}
        if kind == "trainer":
            entry["base"] = world.trainer_name_level_dict[loc.name]
        else:
            entry["base"] = world.encounter_name_level_dict[loc.name]
        if kind == "wild":
            # Which table the slots are in, from the name (as level_scaling.py does).
            entry["table"] = "LAND" if "Land" in loc.name else "WATER" if "Water" in loc.name else "FISHING"
        locations[loc.name] = entry

    def addr(a):
        return {r: a[k] for r, k in revs.items()}

    # Every trainer (rematches included): party address, entry size, vanilla levels.
    trainers = {}
    for tid, t in data.trainers.items():
        p = t.party
        if not p.pokemon:
            continue
        size = 8 if p.pokemon_data_type in {TrainerPokemonDataTypeEnum.NO_ITEM_DEFAULT_MOVES,
                                            TrainerPokemonDataTypeEnum.ITEM_DEFAULT_MOVES} else 16
        trainers[tid] = {"address": addr(p.address), "size": size, "base": p.base_level,
                         "levels": [m.level for m in p.pokemon]}

    # Wild slots used by scaling locations: "MAP_X <slot>" in a table.
    wild = {}
    for name, e in locations.items():
        if e["kind"] != "wild":
            continue
        for sid in e["ids"]:
            map_id, slot = sid.split()
            table = next(t for k, t in data.maps[map_id].encounters.items() if k.name == e["table"])
            s = table.slots[version][int(slot)]
            wild[f'{e["table"]} {sid}'] = {"address": {r: a + int(slot) * 4 for r, a in addr(table.address).items()},
                                           "min": s.min_level, "max": s.max_level}

    static = {}
    for name, e in locations.items():
        if e["kind"] != "static":
            continue
        for sid in e["ids"]:
            p = data.misc_pokemon.get(sid) or data.legendary_pokemon[sid]
            static[sid] = {"address": addr(p.level_address), "level": p.level[version]}

    rematches = {k[:-7]: [r[:-7] for r in v] for k, v in TRAINER_REMATCH_MAP.items()}

    if world.options.skip_elite_four:
        e4 = ("TRAINER_CHAMPION_FIRST_BULBASAUR", "TRAINER_CHAMPION_REMATCH_BULBASAUR")
    else:
        e4 = ("TRAINER_ELITE_FOUR_LORELEI", "TRAINER_ELITE_FOUR_LORELEI_2")
    e4_base = data.trainers[e4[0]].party.base_level
    e4_rematch_adjustment = data.trainers[e4[1]].party.base_level / e4_base

    out = {
        "format": 1,
        "game_version": version,
        "trainer_order": world.trainer_name_list,
        "trainer_levels": world.trainer_level_list,
        "encounter_order": world.encounter_name_list,
        "encounter_levels": world.encounter_level_list,
        "battle_events": battle_events,
        "e4_base_level": e4_base,
        "e4_rematch_adjustment": e4_rematch_adjustment,
        "locations": locations,
        "trainers": trainers,
        "rematches": rematches,
        "wild": wild,
        "static": static,
    }
    (out_dir / "scaling.json").write_text(json.dumps(out, indent=1))
    n = {k: sum(1 for e in locations.values() if e["kind"] == k) for k in ("trainer", "wild", "static")}
    print(f"wrote {out_dir / 'scaling.json'}: {n}, {len(trainers)} trainers, {len(wild)} wild slots, "
          f"{len(static)} static Pokemon, {len(battle_events)} battle events")


if __name__ == "__main__":
    main()
