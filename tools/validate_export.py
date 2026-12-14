"""
Prove an exported logic file means the same thing as AP's own logic.

For many random subsets of the item pool, compare which item locations AP says
are reachable against what our reference evaluator (check_logic.py) says, using
the exported JSON. Any difference means the export or our rule semantics are wrong.

    python validate_export.py "Pokemon FireRed and LeafGreen" frlg.json [options.json] [trials]
"""

import json
import random
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from check_logic import collect, evaluate, sweep  # noqa: E402


def main() -> None:
    game, export_path = sys.argv[1], Path(sys.argv[2])
    overrides = json.loads(Path(sys.argv[3]).read_text()) if len(sys.argv) > 3 and sys.argv[3] != "-" else {}
    trials = int(sys.argv[4]) if len(sys.argv) > 4 else 40

    from BaseClasses import CollectionState
    from worlds.AutoWorld import AutoWorldRegister
    from test.general import setup_multiworld

    data = json.loads(export_path.read_text())
    world_type = AutoWorldRegister.world_types[game]
    steps = ("generate_early", "create_regions", "create_items", "set_rules", "connect_entrances")
    mw = setup_multiworld(world_type, steps, seed=1, options=overrides)
    world = mw.worlds[1]

    pool = [i for i in mw.itempool if i.player == 1]
    # CollectionState(mw) already holds the start inventory; ours has to add it.
    precollected = list(mw.precollected_items[1])
    extra = list(world.get_pre_fill_items()) if hasattr(world, "get_pre_fill_items") else []
    real_locs = [l for l in mw.get_locations(1) if l.address is not None]
    flags = {"entrances_randomized": False}
    rng = random.Random(1234)

    mismatches = 0
    for t in range(trials):
        frac = rng.random()
        subset = [i for i in pool if rng.random() < frac]

        # AP's answer
        state = CollectionState(mw)
        for item in subset + extra:
            state.collect(item, True)
        state.sweep_for_advancements(mw.get_locations(1))
        ap = {l.name for l in real_locs if l.can_reach(state)}

        # Ours
        items = Counter()
        for item in subset + extra + precollected:
            collect(data, items, item.name, item.advancement)
        reached = sweep(data, items, flags)
        ours = {l["name"] for l in data["locations"]
                if l["id"] is not None and l["region"] in reached and evaluate(l["rule"], items, reached, flags)}

        if ap != ours:
            mismatches += 1
            print(f"trial {t}: {len(subset)} items -> AP {len(ap)} vs ours {len(ours)}")
            for n in sorted(ap - ours)[:5]:
                print("   AP only:", n)
            for n in sorted(ours - ap)[:5]:
                print("   ours only:", n)
        else:
            print(f"trial {t}: {len(subset):3d} items -> {len(ap):3d} reachable, match")

    print(f"\n{trials - mismatches}/{trials} trials match")
    sys.exit(1 if mismatches else 0)


if __name__ == "__main__":
    main()
