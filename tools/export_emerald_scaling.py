"""
Level scaling for Emerald, the same way as FireRed (export_frlg_scaling.py).

AP's Emerald world has no level scaling, so this builds what FRLG's world has:
hidden "scaling" event locations in the regions where you meet each trainer,
wild Pokemon and legendary, plus scaling.json in the format romgen::gen3_levels
and the generator already read for FireRed.

  - trainers: one scaling location per trainer you can battle (the region's
    TRAINER_*_REWARD locations in AP's data). The rival fights count as one, with
    all six starter/gender versions. Rematches (TRAINER_X_2.._6) follow the first.
  - wild Pokemon: one scaling location per species per table (land, water, each
    rod), in AP's existing encounter regions, with the rod rules AP uses.
  - legendaries: one per legendary encounter, at its EVENT_ENCOUNTER_* event.

Base levels: a trainer's lowest party level; a wild group's highest max level
(read from the ROM, which AP's data doesn't list); a legendary's level.

Writes the scaling locations into the preset's logic.json (run after
export_ap_world.py) and writes scaling.json.

    python export_emerald_scaling.py <preset dir> <Emerald ROM>
"""

import json
import sys
from pathlib import Path

BATTLE_EVENTS = [
    "EVENT_DEFEAT_ROXANNE", "EVENT_DEFEAT_BRAWLY", "EVENT_DEFEAT_WATTSON", "EVENT_DEFEAT_FLANNERY",
    "EVENT_DEFEAT_NORMAN", "EVENT_DEFEAT_WINONA", "EVENT_DEFEAT_TATE_AND_LIZA", "EVENT_DEFEAT_JUAN",
    "EVENT_DEFEAT_CHAMPION", "EVENT_DEFEAT_MAXIE_AT_SPACE_STATION", "EVENT_DEFEAT_SHELLY", "EVENT_DEFEAT_STEVEN",
]

FISHING = [("OLD_ROD", range(0, 2), "Old Rod"), ("GOOD_ROD", range(2, 5), "Good Rod"),
           ("SUPER_ROD", range(5, 10), "Super Rod")]


def main() -> None:
    preset = Path(sys.argv[1])
    vanilla = Path(sys.argv[2]).read_bytes()

    import bsdiff4
    import pkgutil
    from worlds.pokemon_emerald.data import data, TrainerPokemonDataTypeEnum

    rom = bsdiff4.patch(vanilla, pkgutil.get_data("worlds.pokemon_emerald", "data/base_patch.bsdiff4"))
    logic = json.loads((preset / "logic.json").read_text())
    logic["locations"] = [l for l in logic["locations"] if not l.get("scaling")]
    loc_names = {l["name"] for l in logic["locations"]}
    regions = {r["name"]: r for r in logic["regions"]}
    for r in regions.values():
        r["locations"] = [n for n in r["locations"] if n in loc_names]
    c = data.constants

    def trainer(const):
        return data.trainers[c[const]]

    new_locs, scaling, trainers, wild, static = [], {}, {}, {}, {}

    def add(name, region, kind, ids, base, rule=None, table=None, item="Scaling"):
        assert name not in loc_names and name not in scaling, name
        new_locs.append({"name": name, "id": None, "region": region, "rule": rule or {"rule": "True_"},
                         "event_item": item, "scaling": True})
        regions[region]["locations"].append(name)
        entry = {"kind": kind, "ids": ids, "base": base}
        if table:
            entry["table"] = table
        scaling[name] = entry

    def party(const):
        t = trainer(const)
        p = t.party
        size = 8 if p.pokemon_data_type in {TrainerPokemonDataTypeEnum.NO_ITEM_DEFAULT_MOVES,
                                            TrainerPokemonDataTypeEnum.ITEM_DEFAULT_MOVES} else 16
        levels = [m.level for m in p.pokemon]
        trainers[const] = {"address": {"rev0": p.address}, "size": size, "base": min(levels), "levels": levels}
        return min(levels)

    # Trainers, region by region.
    rematches = {}
    trainer_order = []
    for rname, rd in data.regions.items():
        if rname not in regions:
            continue
        for lname in rd.locations:
            if not (lname.startswith("TRAINER_") and lname.endswith("_REWARD")):
                continue
            const = lname[:-len("_REWARD")]
            if const.startswith("TRAINER_BRENDAN_") and const.endswith("_MUDKIP"):
                stem = const[len("TRAINER_BRENDAN_"):-len("_MUDKIP")]
                ids = [f"TRAINER_{who}_{stem}_{mon}" for who in ("BRENDAN", "MAY") for mon in ("MUDKIP", "TREECKO", "TORCHIC")]
            else:
                ids = [const]
            ids = [i for i in ids if i in c and trainer(i).party.pokemon]
            if not ids:
                continue
            base = min(party(i) for i in ids)
            for i in ids:
                if i.endswith("_1"):
                    more = [f"{i[:-2]}_{n}" for n in range(2, 7) if f"{i[:-2]}_{n}" in c]
                    more = [m for m in more if trainer(m).party.pokemon]
                    for m in more:
                        party(m)
                    if more:
                        rematches[i] = more
            name = f"{data.locations[lname].label} Scaling"
            add(name, rname, "trainer", ids, base, item="Trainer Party")
            trainer_order.append((name, base))

    # Wild Pokemon: AP's encounter regions MAP_X_<TYPE>_ENCOUNTERS.
    encounter_order = []
    tables = {"LAND": "land_encounters", "WATER": "water_encounters", "FISHING": "fishing_encounters"}
    for map_name, m in data.maps.items():
        for kind, enc_type in (("LAND", "LAND"), ("WATER", "WATER"), ("FISHING", "FISHING")):
            region = f"{map_name}_{kind}_ENCOUNTERS"
            if region not in regions:
                continue
            table = next(t for k, t in m.encounters.items() if k.value == enc_type)
            subs = FISHING if kind == "FISHING" else [(None, range(len(table.slots)), None)]
            for sub, slots, rod in subs:
                groups = {}
                for i in slots:
                    groups.setdefault(table.slots[i], []).append(i)
                for n, (species, idx) in enumerate(groups.items(), 1):
                    ids = []
                    top = 1
                    for i in idx:
                        a = table.address + i * 4
                        lo, hi = rom[a], rom[a + 1]
                        assert 1 <= lo <= hi <= 100 and int.from_bytes(rom[a + 2:a + 4], "little") == species, (region, i)
                        wild[f"{kind} {map_name} {i}"] = {"address": {"rev0": a}, "min": lo, "max": hi}
                        ids.append(f"{map_name} {i}")
                        top = max(top, hi)
                    name = f"{region}{'_' + sub if sub else ''} Scaling {n}"
                    rule = {"rule": "Has", "item_name": rod, "count": 1} if rod else None
                    add(name, region, "wild", ids, top, rule=rule, table=kind, item="Wild Encounter")
                    encounter_order.append((name, top))

    # Legendaries, at their encounter events.
    species_name = {v: k[len("SPECIES_"):] for k, v in c.items() if k.startswith("SPECIES_")}
    events = {l["name"]: l["region"] for l in logic["locations"] if l["id"] is None}
    for e in data.legendary_encounters:
        name = species_name[e.species_id]
        ev = f"EVENT_ENCOUNTER_{name}"
        if ev not in events:
            continue
        level = rom[e.address + 2]
        assert level == next(x for x in json.loads(pkgutil.get_data("worlds.pokemon_emerald", "data/extracted_data.json"))
                             ["legendary_encounters"] if x["address"] == e.address)["level"], name
        sid = f"LEGENDARY_{name}"
        static[sid] = {"address": {"rev0": e.address + 2}, "level": level}
        lname = f"Legendary {name.title()} Scaling"
        add(lname, events[ev], "static", [sid], level, item="Static Encounter")
        encounter_order.append((lname, level))

    trainer_order.sort(key=lambda t: t[1])
    encounter_order.sort(key=lambda t: t[1])
    for b in BATTLE_EVENTS:
        assert b in events, b

    logic["locations"] += new_locs
    (preset / "logic.json").write_text(json.dumps(logic, indent=1))
    out = {
        "format": 1,
        "game_version": "emerald",
        "trainer_order": [n for n, _ in trainer_order],
        "trainer_levels": [l for _, l in trainer_order],
        "encounter_order": [n for n, _ in encounter_order],
        "encounter_levels": [l for _, l in encounter_order],
        "battle_events": BATTLE_EVENTS,
        # FireRed's E4/Champion rematch special case doesn't apply (no such names here).
        "e4_base_level": 1,
        "e4_rematch_adjustment": 1.0,
        "locations": scaling,
        "trainers": trainers,
        "rematches": rematches,
        "wild": wild,
        "static": static,
    }
    (preset / "scaling.json").write_text(json.dumps(out, indent=1))
    n = {k: sum(1 for e in scaling.values() if e["kind"] == k) for k in ("trainer", "wild", "static")}
    print(f"wrote scaling: {n}, {len(trainers)} trainer parties, {len(wild)} wild slots, {len(static)} legendaries")


if __name__ == "__main__":
    main()
