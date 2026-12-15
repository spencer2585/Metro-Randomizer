"""Export Ship of Harkinian's shuffleable doors as a doors.json for cross-game door runs.

    python tools/export_soh_doors.py <soh-checkout> modules/oot_soh/default

Reads SoH 9.3.2's entrance shuffle table (soh/Enhancements/randomizer/entrance.cpp),
its region names (location_access/**) and entrance numbers (include/tables/
entrance_table.h), and matches each door to the exported logic (logic.json in the
preset dir), where the age split made two copies of every region and exit:
"<Parent> [child]" with exit "<Parent> -> <Connected> [child]", and the same for adult.

The pool (decided Dec 10): interiors, special interiors, grottos/graves -> "building";
dungeons and Ganon's Castle -> "dungeon". Since Dec 14 also the two-way overworld
transitions -> "overworld" (a run option; the generator mixes them with buildings).
Thieves' Hideout and one-way overworld drops (Gerudo Valley's river) stay vanilla.

"oneways": warp songs and owl drops (run options), each with its exit, region and ages
like a door side, and its SoH entrance number.

Each door gets:
  outside / inside   exit, region, to: the age-less names; the generator adds " [child]"
                     or " [adult]" (aged: true)
  ages               for each side, the ages whose logic has that exit (an exit the age
                     split dropped can't be taken at that age, so it isn't made)
  soh                SoH entrance numbers: "outside" enters the door, "inside" leaves it
                     (what SoH's entrance overrides and `metro_warp` use)
  outside_place / inside_place
                     its rooms on the run map

"places" (run map): locations -> room, unplaced (locations with no room: given at
the start), scenes -> room (scenes that are one room; the
app's fallback when Link doesn't arrive through a door), jump_entrances (warp songs and
blue warps). A room is an overworld area or dungeon (one per scene, see SCENE_ROOMS), or
an interior/grotto/grave (its door's inside region).
"""
import json
import re
import sys
from pathlib import Path

KINDS = {
    "Interior": "building",
    "SpecialInterior": "building",
    "GrottoGrave": "building",
    "Dungeon": "dungeon",
    "GanonDungeon": "dungeon",
    "Overworld": "overworld",
}
# One-way entrances the run can shuffle (doors.json "oneways").
ONE_WAY_KINDS = {"WarpSong": "warp_song", "OwlDrop": "owl"}
AGES = ("child", "adult")

# Doors whose way out the apworld leads somewhere else than 9.3.2's table says
BACK_TO = {"Deku Theater": "Lost Woods"}

# Where a one-way entrance lands, when the apworld names it differently
ONE_WAY_TO = {"DMC Pad Entry": "DMC Central Local"}

# SoH 9.3.2 regions the apworld (written for SoH 9.2.x) names differently, mostly
# overworld spots that 9.3.2 split off from the area around them
RENAMES = {
    "KF Link's Porch": "Kokiri Forest",
    "Kak Windmill Lower": "Kak Windmill",
    "Kak Behind Potion Shop": "Kak Backyard",
    "KF Outside Lost Woods": "Kokiri Forest",
    "SFM Outside Fairy Grotto": "Sacred Forest Meadow",
    "ZR Atop Ladder": "Zora River",
    "Death Mountain Rockfall": "Death Mountain Summit",
    "Hyrule Castle Moat": "Hyrule Castle Grounds",
    "Hyrule Castle Past Gate": "Hyrule Castle Grounds",
    "Castle Grounds From Grotto": "Castle Grounds",
    "Castle Grounds From Great Fairy": "Castle Grounds",
    "Desert Colossus From Spirit Entryway": "Desert Colossus Outside Temple",
    "DMC Temple Exit": "DMC Central Local",
    "DMC Temple Entry": "DMC Central Local",
    "DMC Blocked Exit": "DMC Lower Nearby",
    "DMC Blocked Entry": "DMC Lower Local",
    "DMC Pot Grotto Exit": "DMC Lower Nearby",
    "DMC Pot Grotto Entry": "DMC Lower Local",
    "DMC Scrub Grotto": "DMC Hammer Grotto",
    "DMC Rock Grotto": "DMC Upper Nearby",
    "DMC Rocks Grotto Entry": "DMC Upper Local",
    # overworld transitions (Dec 14)
    "HF to Lake Hylia": "Hyrule Field",
    "DMC Pots Entry": "DMC Lower Local",
    "DMC Pots": "DMC Lower Nearby",
    "DMC Upper Entry": "DMC Upper Local",
    "DMC Crate": "DMC Upper Nearby",
}


# Room names for the run map: overworld areas and dungeons are one room per scene
# (day/night versions and boss rooms join their area/dungeon); an interior, grotto or
# grave is its door's inside region.
SCENE_ROOMS = {
    "SCENE_DEKU_TREE": "Deku Tree", "SCENE_DEKU_TREE_BOSS": "Deku Tree",
    "SCENE_DODONGOS_CAVERN": "Dodongo's Cavern", "SCENE_DODONGOS_CAVERN_BOSS": "Dodongo's Cavern",
    "SCENE_JABU_JABU": "Jabu-Jabu's Belly", "SCENE_JABU_JABU_BOSS": "Jabu-Jabu's Belly",
    "SCENE_FOREST_TEMPLE": "Forest Temple", "SCENE_FOREST_TEMPLE_BOSS": "Forest Temple",
    "SCENE_FIRE_TEMPLE": "Fire Temple", "SCENE_FIRE_TEMPLE_BOSS": "Fire Temple",
    "SCENE_WATER_TEMPLE": "Water Temple", "SCENE_WATER_TEMPLE_BOSS": "Water Temple",
    "SCENE_SPIRIT_TEMPLE": "Spirit Temple", "SCENE_SPIRIT_TEMPLE_BOSS": "Spirit Temple",
    "SCENE_SHADOW_TEMPLE": "Shadow Temple", "SCENE_SHADOW_TEMPLE_BOSS": "Shadow Temple",
    "SCENE_BOTTOM_OF_THE_WELL": "Bottom of the Well", "SCENE_ICE_CAVERN": "Ice Cavern",
    "SCENE_GERUDO_TRAINING_GROUND": "Gerudo Training Ground",
    "SCENE_INSIDE_GANONS_CASTLE": "Ganon's Castle", "SCENE_INSIDE_GANONS_CASTLE_COLLAPSE": "Ganon's Castle",
    "SCENE_GANONS_TOWER": "Ganon's Tower", "SCENE_GANONDORF_BOSS": "Ganon's Tower",
    "SCENE_GANONS_TOWER_COLLAPSE_INTERIOR": "Ganon's Tower", "SCENE_GANONS_TOWER_COLLAPSE_EXTERIOR": "Ganon's Tower",
    "SCENE_GANON_BOSS": "Ganon's Tower",
    "SCENE_THIEVES_HIDEOUT": "Thieves' Hideout",
    "SCENE_MARKET_ENTRANCE_DAY": "Market Entrance", "SCENE_MARKET_ENTRANCE_NIGHT": "Market Entrance",
    "SCENE_MARKET_ENTRANCE_RUINS": "Market Entrance",
    "SCENE_BACK_ALLEY_DAY": "Back Alley", "SCENE_BACK_ALLEY_NIGHT": "Back Alley",
    "SCENE_MARKET_DAY": "Market", "SCENE_MARKET_NIGHT": "Market", "SCENE_MARKET_RUINS": "Market",
    "SCENE_TEMPLE_OF_TIME_EXTERIOR_DAY": "Temple of Time Exterior",
    "SCENE_TEMPLE_OF_TIME_EXTERIOR_NIGHT": "Temple of Time Exterior",
    "SCENE_TEMPLE_OF_TIME_EXTERIOR_RUINS": "Temple of Time Exterior",
    "SCENE_TEMPLE_OF_TIME": "Temple of Time",
    "SCENE_CASTLE_COURTYARD_GUARDS_DAY": "Castle Courtyard", "SCENE_CASTLE_COURTYARD_GUARDS_NIGHT": "Castle Courtyard",
    "SCENE_CASTLE_COURTYARD_ZELDA": "Castle Courtyard",
    "SCENE_HYRULE_FIELD": "Hyrule Field", "SCENE_KAKARIKO_VILLAGE": "Kakariko Village",
    "SCENE_GRAVEYARD": "Graveyard", "SCENE_ZORAS_RIVER": "Zora's River", "SCENE_KOKIRI_FOREST": "Kokiri Forest",
    "SCENE_SACRED_FOREST_MEADOW": "Sacred Forest Meadow", "SCENE_LAKE_HYLIA": "Lake Hylia",
    "SCENE_ZORAS_DOMAIN": "Zora's Domain", "SCENE_ZORAS_FOUNTAIN": "Zora's Fountain",
    "SCENE_GERUDO_VALLEY": "Gerudo Valley", "SCENE_LOST_WOODS": "Lost Woods",
    "SCENE_DESERT_COLOSSUS": "Desert Colossus", "SCENE_GERUDOS_FORTRESS": "Gerudo's Fortress",
    "SCENE_HAUNTED_WASTELAND": "Haunted Wasteland", "SCENE_HYRULE_CASTLE": "Hyrule Castle",
    "SCENE_OUTSIDE_GANONS_CASTLE": "Hyrule Castle", "SCENE_DEATH_MOUNTAIN_TRAIL": "Death Mountain Trail",
    "SCENE_DEATH_MOUNTAIN_CRATER": "Death Mountain Crater", "SCENE_GORON_CITY": "Goron City",
    "SCENE_LON_LON_RANCH": "Lon Lon Ranch",
}


def main(soh, preset):
    soh, preset = Path(soh), Path(preset)
    rando = soh / "soh/soh/Enhancements/randomizer"

    region_names, region_scene = {}, {}
    for p in (rando / "location_access").rglob("*.cpp"):
        for m in re.finditer(r'areaTable\[(RR_\w+)\]\s*=\s*Region\(\s*"((?:[^"\\]|\\.)*)",\s*(\w+)', p.read_text()):
            region_names[m.group(1)] = m.group(2)
            region_scene[m.group(2)] = m.group(3)
    # apworld region names -> scene (directly, or through the renames)
    for old, new in RENAMES.items():
        if old in region_scene:
            region_scene.setdefault(new, region_scene[old])

    entrances = {}
    for m in re.finditer(r"/\*\s*(0x[0-9A-Fa-f]+)\s*\*/\s*DEFINE_ENTRANCE\((ENTR_\w+)",
                         (soh / "soh/include/tables/entrance_table.h").read_text()):
        entrances[m.group(2)] = int(m.group(1), 16)

    # grotto entrances: ENTRANCE_GROTTO_LOAD/EXIT(offset) = 0x700/0x800 + offset
    misc = (rando / "randomizerEnums/RandomizerMiscEnums.h").read_text()
    for i, name in enumerate(re.findall(r"RANDO_ENUM_ITEM\((GROTTO_\w+_OFFSET)\)", misc)):
        entrances[f"ENTRANCE_GROTTO_LOAD({name})"] = 0x700 + i
        entrances[f"ENTRANCE_GROTTO_EXIT({name})"] = 0x800 + i

    text = (rando / "entrance.cpp").read_text()
    table = text[text.index("entranceShuffleTable = {"):]
    table = table[: table.index("};")]
    entry = r"\{\s*EntranceType::(\w+),\s*(RR_\w+),\s*(RR_\w+),\s*(ENTR_\w+|ENTRANCE_GROTTO_\w+\(\w+\))\s*\}"
    pairs = re.findall(r"\{\s*" + entry + r",\s*" + entry + r"\s*\}", table)

    logic = json.loads((preset / "logic.json").read_text(encoding="utf-8"))
    exits = {(r["name"], e["name"]): e.get("to") for r in logic["regions"] for e in r.get("exits", [])}
    regions = {r["name"] for r in logic["regions"]}

    doors, problems = [], []
    for kind, parent, connected, enter, kind2, back_from, back_to, leave in pairs:
        if kind not in KINDS:
            continue
        if back_from != connected and kind != "Overworld":
            problems.append(f"{parent}: reverse entrance doesn't leave {connected}")
            continue

        def name(rr, other):
            if rr == "RR_KAK_POTION_SHOP":  # one region in 9.3.2, front and back in the apworld
                return "Kak Potion Shop Back" if other == "RR_KAK_BEHIND_POTION_SHOP" else "Kak Potion Shop Front"
            n = region_names[rr]
            return RENAMES.get(n, n)

        p_name, c_name = name(parent, connected), name(connected, parent)
        back_name = BACK_TO.get(c_name, name(back_to, connected))  # some dungeons come out somewhere else
        # where the way back is taken: the area itself (an overworld area SoH split in
        # two, like LW Bridge From Forest / LW Bridge, is left from the other part)
        b_name = name(back_from, back_to) if kind == "Overworld" else c_name
        door = {
            # overworld transitions are named by both ends (several lead into one area)
            "name": f"{p_name} → {c_name}" if kind == "Overworld" else c_name,
            "type": KINDS[kind],
            "aged": True,
            "outside": {"exit": f"{p_name} -> {c_name}", "region": p_name, "to": c_name},
            "inside": {"exit": f"{b_name} -> {back_name}", "region": b_name, "to": back_name},
            "ages": {"outside": [], "inside": []},
            "soh": {"outside": entrances[enter], "inside": entrances[leave]},
            "soh_kind": kind,
            "outside_place": p_name,
            "inside_place": c_name,
        }
        for side in ("outside", "inside"):
            s = door[side]
            for age in AGES:
                key = (f"{s['region']} [{age}]", f"{s['exit']} [{age}]")
                if key in exits:
                    if exits[key] != f"{s['to']} [{age}]":
                        problems.append(f"{key}: leads to {exits[key]}")
                    door["ages"][side].append(age)
            for age in AGES:
                for n in (f"{s['region']} [{age}]", f"{s['to']} [{age}]"):
                    if n not in regions:
                        problems.append(f"no region {n}")
            if not door["ages"][side]:
                problems.append(f"{door['name']}: no age can take its {side} exit")
        doors.append(door)

    oneways = []
    single = re.findall(r"\{\s*" + entry + r",\s*NO_RETURN_ENTRANCE\s*\}", table)
    for kind, parent, connected, enter in single:
        if kind not in ONE_WAY_KINDS:
            continue
        p_name, c_name = region_names[parent], region_names[connected]
        p_name, c_name = RENAMES.get(p_name, p_name), ONE_WAY_TO.get(c_name, RENAMES.get(c_name, c_name))
        ow = {"name": p_name, "type": ONE_WAY_KINDS[kind], "aged": True,
              "exit": f"{p_name} -> {c_name}", "region": p_name, "to": c_name, "ages": [],
              "soh": entrances[enter], "soh_kind": kind}
        for age in AGES:
            key = (f"{p_name} [{age}]", f"{ow['exit']} [{age}]")
            if key in exits:
                if exits[key] != f"{c_name} [{age}]":
                    problems.append(f"{key}: leads to {exits[key]}")
                ow["ages"].append(age)
        if not ow["ages"]:
            problems.append(f"{p_name}: no age can take {ow['exit']}")
        oneways.append(ow)

    names = [d["name"] for d in doors]
    dupes = {n for n in names if names.count(n) > 1}
    for d in doors:
        if d["name"] in dupes:  # e.g. two doors into the same grotto type: name by the outside too
            d["name"] = f"{d['inside_place']} ({d['outside_place']})"

    places = rooms(doors, logic, region_scene, soh, problems)
    # warp songs, blue warps and owl drops: jumps, not paths, on the map
    places["jump_entrances"] = sorted(n for e, n in entrances.items() if "WARP_PAD" in e or "BLUE_WARP" in e or "OWL_DROP" in e)
    out = {"format": 1, "game": "Ship of Harkinian", "doors": doors, "oneways": oneways, "places": places,
           "drop_start_exits": []}
    (preset / "doors.json").write_text(json.dumps(out, indent=1, ensure_ascii=False), encoding="utf-8")
    kinds = {}
    for d in doors + oneways:
        kinds[d["soh_kind"]] = kinds.get(d["soh_kind"], 0) + 1
    print(f"{len(doors)} doors {kinds} -> {preset / 'doors.json'}")
    for p in problems:
        print("  problem:", p)


def rooms(doors, logic, region_scene, soh, problems):
    """Rooms for the run map: each door side's room, each location's room, and scene ->
    room for the scenes that are one room (the app's fallback when an arrival isn't
    through a door)."""
    scene_ids = json.loads((Path(__file__).parent.parent / "modules/oot_soh/soh_tables.json").read_text())["scenes"]
    # interiors, grottos and graves are their door's inside region

    scene_regions = {}
    for r, sc in region_scene.items():
        scene_regions.setdefault(sc, []).append(r)

    def shared_words(a, b):
        n = 0
        for x, y in zip(a.split(), b.split()):
            if x != y:
                break
            n += 1
        return n

    def scene_of(region):
        if region in region_scene:
            return region_scene[region]
        # a region the apworld names differently: the 9.3.2 region it shares most words with
        best = max(region_scene, key=lambda r: shared_words(r, region))
        return region_scene[best] if shared_words(best, region) >= 2 else None

    interiors = {}  # scene -> [inside regions]
    for d in doors:
        if d["type"] == "building":
            interiors.setdefault(scene_of(d["inside"]["region"]), []).append(d["inside"]["region"])

    def scene_room(scene):
        if scene in SCENE_ROOMS:
            return SCENE_ROOMS[scene]
        names = sorted(scene_regions.get(scene, []), key=len)
        return names[0] if names and scene != "SCENE_ID_MAX" else None

    def room(region):
        region = region.split(" [")[0]
        scene = scene_of(region)
        if scene is None:
            return None
        inside = interiors.get(scene, [])
        if region in inside:
            return region
        if inside:
            # another part of an interior (Kak Windmill Upper -> Kak Windmill)
            best = max(inside, key=lambda r: shared_words(r, region))
            if shared_words(best, region) > 0:
                return best
            if len(inside) == 1:
                return inside[0]  # Beyond Door of Time -> Temple of Time
            # a place in a scene several interiors share that isn't one of their doors
            # (OGC Great Fairy Fountain)
            return region
        return scene_room(scene)

    for d in doors:
        for side in ("outside", "inside"):
            r = room(d[side]["region"])
            if r is None:
                problems.append(f"{d['name']}: no room for {d[side]['region']}")
                r = d[side]["region"]
            d[f"{side}_place"] = r

    locations, missing, unplaced = {}, set(), []
    for l in logic["locations"]:
        if l.get("id") is None:
            continue
        r = room(l["region"])
        if r is not None:
            locations[l["name"]] = r
        elif l["region"] in ("Menu", logic.get("start_region")):
            unplaced.append(l["name"])  # given at the start (Link's Pocket): no room
        else:
            missing.add(l["region"])
    for m in sorted(missing):
        problems.append(f"no room for locations in {m}")

    scenes = {}
    for scene, num in scene_ids.items():
        inside = interiors.get(scene, [])
        if len(inside) == 1 or (inside and all(shared_words(r, inside[0]) >= 2 for r in inside)):
            scenes[str(num)] = inside[0]  # (two doors into one place: Impa's House and its back)
        elif not inside and scene_room(scene):
            scenes[str(num)] = scene_room(scene)
    return {"locations": locations, "unplaced": sorted(unplaced), "scenes": scenes}


if __name__ == "__main__":
    main(*sys.argv[1:3])
