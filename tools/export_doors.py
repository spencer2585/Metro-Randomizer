"""
Export a game's shufflable doors for cross-game entrance randomization.

    python export_doors.py "<AP game name>" <preset dir>      (reads logic.json, writes doors.json)

A door is a pair of exits from our logic export: `outside` (from the overworld side
into the building/dungeon) and `inside` (back out). The generator rewires pairs
across games; the play session needs the runtime ids:

  * FRLG: the warp destination (map group, map number, warp id) the game picks
    when that exit is taken (sWarpDestination), straight from AP's warp data.
      outside.dest -> where taking the outside door lands (inside the building)
      inside.dest  -> where taking the inside exit lands (outside the door)
  * Emerald: the same as FRLG (sWarpDestination), from AP's warp data. AP has
    no entrance shuffle for Emerald, so which warps are doors is decided here:
    a two-way warp from a town, city or route into an indoor map or a cave.
  * ALttP: entering uses an entrance id ($010E), leaving uses the exit's room id
    ($A0) - both from AP's EntranceShuffle tables.
      entrance_id  -> loads the inside of this door
      exit_room    -> leaving as this room puts Link outside this door

Pool (v1, decided Dec 2026): buildings and dungeons, coupled, type-matched.
"""

import json
import sys
from pathlib import Path

FRLG = "Pokemon FireRed and LeafGreen"
ALTTP = "A Link to the Past"
EMERALD = "Pokemon Emerald"


def exits_by_name(logic):
    out = {}
    for r in logic["regions"]:
        for e in r["exits"]:
            out[e["name"]] = (r["name"], e["to"])
    return out


def map_name(const: str) -> str:
    """MAP_PEWTER_CITY_MUSEUM_1F -> Pewter City Museum 1F."""
    words = const.removeprefix("MAP_").split("_")
    out = []
    import re
    for w in words:
        if re.fullmatch(r"B?\d+F|\d+[A-Z]?", w):  # floors (1F, B2F) and plain numbers stay
            out.append(w)
        else:
            m = re.fullmatch(r"([A-Z]+)(\d+)", w)  # HOUSE1 -> House 1
            out.append(f"{m[1].capitalize()} {m[2]}" if m else w.capitalize())
    name = " ".join(out)
    for a, b in (("Pokemon", "Pokémon"), ("Ss Anne", "S.S. Anne"), ("Mt ", "Mt. ")):
        name = name.replace(a, b)
    return name


def frlg_place(const: str) -> str:
    """The map's room on the run map: floors of one building/dungeon are one room
    (stairs inside aren't shuffled). MAP_MT_MOON_B1F -> Mt. Moon."""
    import re
    name = map_name(const)
    if name.startswith(("S.S. Anne", "Ssanne")):
        return "S.S. Anne"
    name = re.sub(r" (B?\d+F|Roof|Elevator)\b.*$", "", name)
    return re.sub(r" Room \d+$", "", name)


# ALttP overworld areas ($8A, the area's first screen) with any door in them;
# areas with no doors aren't rooms on the map (walking through them joins the
# rooms either side).
ALTTP_AREAS = {
    0x00: "Lost Woods", 0x02: "Lumberjacks", 0x03: "West Death Mountain", 0x05: "East Death Mountain",
    0x0A: "Death Mountain foothills", 0x0F: "Zora's Waterfall", 0x11: "Fortune Teller grove",
    0x13: "Sanctuary grounds", 0x14: "Graveyard", 0x15: "North river", 0x16: "Witch's Hut riverside",
    0x18: "Kakariko Village", 0x1B: "Hyrule Castle grounds", 0x1E: "Eastern Palace grounds",
    0x22: "Blacksmith's yard", 0x28: "Maze Race", 0x29: "Library street", 0x2B: "Central fields",
    0x2C: "Link's House grounds", 0x2E: "Tree line", 0x2F: "Eastern shore", 0x30: "Desert of Mystery",
    0x32: "Flute Boy's Meadow", 0x34: "Hylia south fields", 0x35: "Lake Hylia", 0x37: "Ice Rod Cave shore",
    0x3A: "Desert pass", 0x3B: "Dam riverbank", 0x40: "Skull Woods forest", 0x42: "Dark Lumberjacks",
    0x43: "West Dark Death Mountain", 0x45: "East Dark Death Mountain", 0x47: "Turtle Rock peak",
    0x4A: "Bumper Cave ridge", 0x51: "Dark Fortune Teller grove", 0x53: "Dark Chapel grounds",
    0x56: "Dark Witch's Hut riverside", 0x58: "Village of Outcasts", 0x5A: "Red Shield Shop yard",
    0x5B: "Pyramid of Power", 0x5E: "Palace of Darkness grounds", 0x62: "Hammer Pegs", 0x69: "Archery Game street",
    0x6B: "Dark central fields", 0x6C: "Bomb Shop grounds", 0x6E: "Dark tree line", 0x6F: "Dark eastern shore",
    0x70: "Mire swamp", 0x74: "Hype Cave fields", 0x75: "Dark Lake Hylia", 0x77: "Dark Lake Hylia ledge",
    0x7B: "Swamp",
    # No doors, but items (so they're rooms too):
    0x07: "Zora's Domain", 0x2A: "Haunted Grove", 0x2D: "Hyrule Bridge", 0x4F: "Catfish's lake",
    0x68: "Digging Game", 0x6A: "Stumpy's grove",
}
# Doors that open into the same dungeon/cave (one room on the map).
ALTTP_INSIDE = {
    "Dark Death Mountain Ledge (West)": "Turtle Rock", "Dark Death Mountain Ledge (East)": "Turtle Rock",
    "Turtle Rock Isolated Ledge Entrance": "Turtle Rock", "Hyrule Castle Secret Entrance Stairs": "Secret Passage",
    "Kakariko Well Cave": "Kakariko Well", "Bat Cave Cave": "Bat Cave", "Lost Woods Hideout Stump": "Lost Woods Hideout",
    "Lumberjack Tree Cave": "Lumberjack Tree", "Spectacle Rock Cave Peak": "Spectacle Rock Cave",
    "Hookshot Cave Back Entrance": "Hookshot Cave",
    # Drops into places you can only walk out of (the item is in the part you fall into).
    "Kakariko Well Drop": "Kakariko Well", "Bat Cave Drop": "Bat Cave", "Lost Woods Hideout Drop": "Lost Woods Hideout",
    "Lumberjack Tree Tree": "Lumberjack Tree",
}


APOSTROPHES = {"Links": "Link's", "Sahasrahlas": "Sahasrahla's", "Blacksmiths": "Blacksmith's",
               "Agahnims": "Agahnim's", "Ganons": "Ganon's", "Aginahs": "Aginah's", "Kings": "King's",
               "Blinds": "Blind's"}


def alttp_inside_place(name: str) -> str:
    n = _alttp_inside_place(name)
    return " ".join(APOSTROPHES.get(w, w) for w in n.split(" "))


def _alttp_inside_place(name: str) -> str:
    import re
    if name in ALTTP_INSIDE:
        return ALTTP_INSIDE[name]
    n = re.sub(r" \((East|West|North|South|Top|Bottom|Middle)\)$", "", name)
    n = re.sub(r" (Entrance|Door|First Section|Second Section|Final Section)( Door)?$", "", n)
    n = n.replace(" Entrance", "").replace(" First Section", "").replace(" Second Section", "").replace(" Final Section", "")
    return n


def export_frlg(logic):
    import importlib
    from worlds.AutoWorld import AutoWorldRegister
    mod = importlib.import_module(AutoWorldRegister.world_types[FRLG].__module__.rsplit(".", 1)[0])
    data = importlib.import_module(mod.__name__ + ".data").data
    ent = importlib.import_module(mod.__name__ + ".entrances")
    exits = exits_by_name(logic)

    pools = {
        "building": (ent.POKEMON_CENTER_ENTRANCES + ent.GYM_ENTRANCES + ent.MART_ENTRANCES
                     + ent.SINGLE_BUILDING_ENTRANCES + ent.MULTI_BUILDING_ENTRANCES,
                     ent.POKEMON_CENTER_EXITS + ent.GYM_EXITS + ent.MART_EXITS
                     + ent.SINGLE_BUILDING_EXITS + ent.MULTI_BUILDING_EXITS),
        "dungeon": (ent.SINGLE_DUNGEON_ENTRANCES + ent.MULTI_DUNGEON_ENTRANCES,
                    ent.SINGLE_DUNGEON_EXITS + ent.MULTI_DUNGEON_EXITS),
    }
    # Doors we leave alone: the player's house (new game start, first respawn point).
    skip = {"Player's House Entrance", "Player's House 1F Exit"}

    warp_by_name = {w.name: w for w in data.warps.values() if w.name}

    def map_id(name):
        v = data.constants[name]
        return v >> 8, v & 0xFF

    def dest(w):
        g, n = map_id(w.dest_map)
        return {"dest": [g, n, w.dest_ids[0]], "dests": [[g, n, i] for i in w.dest_ids]}

    doors, problems = [], []
    for kind, (outs, ins) in pools.items():
        ins_left = [x for x in ins if x not in skip]
        for o in outs:
            if o in skip:
                continue
            wo = warp_by_name.get(o)
            if wo is None or o not in exits:
                problems.append(f"{o}: no warp/exit")
                continue
            # The inside exit is the warp going back the other way.
            match = [x for x in ins_left if x in warp_by_name and warp_by_name[x].connects_to(wo)
                     and wo.connects_to(warp_by_name[x])]
            if len(match) != 1 or match[0] not in exits:
                problems.append(f"{o}: inside exit not found ({match})")
                continue
            i = match[0]
            ins_left.remove(i)
            wi = warp_by_name[i]
            if "MAP_DYNAMIC" in (wo.dest_map, wi.dest_map):
                problems.append(f"{o}: dynamic warp, skipped")
                continue
            doors.append({
                "name": o, "type": kind,
                "outside": {"exit": o, "region": exits[o][0], "to": exits[o][1], **dest(wo)},
                "inside": {"exit": i, "region": exits[i][0], "to": exits[i][1], **dest(wi)},
                # For the map: the room the door is in (where its way out lands)
                # and the room behind it (where the door lands).
                "outside_place": frlg_place(wi.dest_map),
                "inside_place": frlg_place(wo.dest_map),
            })
    # Every map's room, for following the player around (map group/number -> room).
    places = {}
    for c, v in data.constants.items():
        if c.startswith("MAP_") and isinstance(v, int) and c not in ("MAP_DYNAMIC", "MAP_UNDEFINED", "MAP_GROUPS_COUNT") and v < 0x10000:
            places.setdefault(f"{v >> 8}.{v & 0xFF}", frlg_place(c))
    return doors, problems, {"maps": places}


def export_alttp(logic):
    """Doors whose way out goes through the game's exit table (dungeons and caves
    with more than one door). Leaving one of those is identified by its room id
    and can be redirected by setting the room id (verified in the real game by
    crates/session/examples/zdoors.rs). Single-door houses and caves are left
    out for now: the game sends you back out by a saved copy of where you came
    in, which we can't fake yet."""
    import worlds.alttp.EntranceShuffle as ES
    exits = exits_by_name(logic)
    dungeons = set(ES.LW_Dungeon_Entrances + ES.LW_Dungeon_Entrances_Must_Exit
                   + ES.DW_Dungeon_Entrances + ES.DW_Dungeon_Entrances_Must_Exit)
    # Left alone: Link's house and the save & quit spots, Ganon's/Agahnim's towers,
    # Hyrule Castle's main door (escape start), and Inverted-only names.
    skip = {"Links House", "Sanctuary", "Old Man Cave (East)", "Old Man Cave (West)", "Old Man House (Bottom)",
            "Old Man House (Top)", "Death Mountain Return Cave (West)", "Death Mountain Return Cave (East)",
            "Ganons Tower", "Agahnims Tower", "Hyrule Castle Entrance (South)", "Pyramid Entrance",
            "Pyramid Fairy", "Dark Sanctuary Hint"}
    tuple_exits = {name: v for name, v in ES.exit_ids.items() if isinstance(v, tuple) and v[0] is not None}

    doors, problems = [], []
    for o, entry in ES.door_addresses.items():
        if o in skip or o.startswith("Inverted") or o not in exits:
            continue
        if not isinstance(entry, tuple) or not isinstance(entry[1], tuple):
            continue
        door_index, exit_data = entry
        cands = [x for x, v in tuple_exits.items() if v[0] == door_index + 1 and x in exits and not x.startswith("Inverted")]
        if len(cands) != 1:
            if cands:
                problems.append(f"{o}: ambiguous inside exit {cands}")
            continue
        i = cands[0]
        doors.append({
            "name": o, "type": "dungeon" if o in dungeons else "building",
            "outside": {"exit": o, "region": exits[o][0], "to": exits[o][1]},
            "inside": {"exit": i, "region": exits[i][0], "to": exits[i][1]},
            "entrance_id": tuple_exits[i][0],
            "exit_room": exit_data[0],
            # Where AP says Link stands after leaving (overworld area, y, x), for checks.
            "outside_spot": [exit_data[1], exit_data[5], exit_data[6]],
            # The world the door is in (overworld areas 0x40+ are the Dark World).
            # Its inside counts as that world: logic assumes so (bunny or not).
            "world": "dark" if exit_data[1] >= 0x40 else "light",
            # For the map: the overworld area it's in, and the dungeon/cave behind it.
            "outside_place": ALTTP_AREAS.get(exit_data[1], f"Overworld {exit_data[1]:#04x}"),
            "outside_area": exit_data[1],
            "inside_place": alttp_inside_place(o),
        })
    rooms = [d["exit_room"] for d in doors]
    dup = {r for r in rooms if rooms.count(r) > 1}
    for d in [d for d in doors if d["exit_room"] in dup]:
        problems.append(f"{d['name']}: room {d['exit_room']:#x} is shared with another door, skipped")
    doors = [d for d in doors if d["exit_room"] not in dup]
    # Doors that failed the in-game check (zdoors) are listed here and left out.
    bad = Path(__file__).with_name("alttp_bad_doors.json")
    if bad.exists():
        for name in json.loads(bad.read_text()):
            problems.append(f"{name}: failed the in-game door check, skipped")
        doors = [d for d in doors if d["name"] not in set(json.loads(bad.read_text()))]

    # Every door (shuffled or not), for following the player around: the room
    # Link is in when he comes out of a door (its exit room) and the entrance
    # id that loads it both name the place behind that door; overworld areas
    # come from ALTTP_AREAS.
    rooms, entrances = {}, {}
    for o, (door_index, exit_data) in ES.door_addresses.items():
        if o.startswith("Inverted") or not isinstance(exit_data, tuple) or exit_data[1] not in ALTTP_AREAS:
            continue
        place = alttp_inside_place(o)
        entrances.setdefault(str(door_index + 1), place)
        r = str(exit_data[0])
        if rooms.get(r, place) != place:
            rooms[r] = None  # a room shared by two places: not used
        else:
            rooms[r] = place
    rooms = {k: v for k, v in rooms.items() if v}
    return doors, problems, {"areas": {str(a): n for a, n in ALTTP_AREAS.items()}, "rooms": rooms,
                             "entrances": entrances}


# Emerald warps we leave alone (map name prefixes, either side): the houses and lab
# of the opening, places whose warps change while playing (Trick House, Mirage
# Tower, secret bases, the Battle Frontier), and islands only event tickets reach.
EMERALD_SKIP = ("MAP_LITTLEROOT_TOWN_BRENDANS_HOUSE", "MAP_LITTLEROOT_TOWN_MAYS_HOUSE",
                "MAP_LITTLEROOT_TOWN_PROFESSOR_BIRCHS_LAB", "MAP_ROUTE110_TRICK_HOUSE", "MAP_MIRAGE_TOWER",
                "MAP_SECRET_BASE", "MAP_BATTLE_FRONTIER", "MAP_ARTISAN_CAVE", "MAP_TRAINER_HILL",
                "MAP_SOUTHERN_ISLAND", "MAP_BIRTH_ISLAND", "MAP_FARAWAY_ISLAND", "MAP_NAVEL_ROCK", "MAP_DYNAMIC")
# Indoor maps that count as dungeons (caves are dungeons anyway).
EMERALD_DUNGEONS = ("MAP_AQUA_HIDEOUT", "MAP_MAGMA_HIDEOUT", "MAP_MT_PYRE_1F", "MAP_ROUTE119_WEATHER_INSTITUTE",
                    "MAP_SKY_PILLAR", "MAP_SEAFLOOR_CAVERN", "MAP_NEW_MAUVILLE", "MAP_ABANDONED_SHIP",
                    "MAP_CAVE_OF_ORIGIN", "MAP_VICTORY_ROAD", "MAP_SEALED_CHAMBER", "MAP_SHOAL_CAVE")
OUTDOOR = {1, 2, 3, 6}       # map types: town, city, route, ocean route
UNDERGROUND = 4


def emerald_place(const: str) -> str:
    """The map's room on the run map: floors and parts of one building or cave are
    one room. MAP_GRANITE_CAVE_B1F -> Granite Cave."""
    import re
    name = map_name(const)
    if name.startswith("Abandoned Ship"):
        return "Abandoned Ship"
    name = re.sub(r" (B?\d+F|Roof|Elevator|Stevens Room|Entrance|Corridors?|Rooms?|Deck|Captains Office|Hidden Floor|"
                  r"Low Tide|High Tide|Ice Room|Lower Room|Inner Room|Upper Room|Room \d+|Lobby)\b.*$", "", name)
    return name.strip()


def export_emerald(logic, rom: bytes):
    from worlds.pokemon_emerald.data import data
    sys.path.insert(0, str(Path(__file__).parent))
    from check_logic import sweep, collect
    from collections import Counter

    exits = exits_by_name(logic)
    kind = {n: rom[m.header_address + 0x17] for n, m in data.maps.items()}
    # What's reachable with everything (doors elsewhere would be dead ends).
    items = Counter()
    for it in logic["pool"]:
        for _ in range(it["count"]):
            collect(logic, items, it["name"])
    for name, n in logic.get("precollected", {}).items() if isinstance(logic.get("precollected"), dict) else []:
        for _ in range(n):
            collect(logic, items, name)
    reached = sweep(logic, items, {"entrances_randomized": False})

    def map_id(name):
        v = data.constants[name]
        return v >> 8, v & 0xFF

    def dest(w):
        g, n = map_id(w.dest_map)
        return {"dest": [g, n, w.dest_ids[0]], "dests": [[g, n, i] for i in w.dest_ids]}

    doors, problems = [], []
    for code, w in data.warps.items():
        if w.is_one_way or kind.get(w.source_map) not in OUTDOOR:
            continue
        inside_kind = kind.get(w.dest_map)
        if inside_kind not in (UNDERGROUND, 8):
            continue
        if any(m.startswith(EMERALD_SKIP) for m in (w.source_map, w.dest_map)):
            continue
        back = data.warp_map.get(code)
        if back is None or back not in data.warps or data.warps[back].is_one_way:
            problems.append(f"{code}: no way back")
            continue
        wi = data.warps[back]
        if code not in exits or back not in exits:
            problems.append(f"{code}: not an exit in the logic")
            continue
        if exits[code][0] not in reached or exits[back][0] not in reached:
            problems.append(f"{code}: not reachable in this preset")
            continue
        typ = "dungeon" if inside_kind == UNDERGROUND or w.dest_map.startswith(EMERALD_DUNGEONS) else "building"
        doors.append({
            "name": f"{map_name(w.source_map)} → {map_name(w.dest_map)}" + (f" ({w.source_ids[0]})" if sum(
                1 for x in data.warps.values() if x.source_map == w.source_map and x.dest_map == w.dest_map
                and not x.is_one_way) > 1 else ""),
            "type": typ,
            "outside": {"exit": code, "region": exits[code][0], "to": exits[code][1], **dest(w)},
            "inside": {"exit": back, "region": exits[back][0], "to": exits[back][1], **dest(wi)},
            "outside_place": emerald_place(w.source_map),
            "inside_place": emerald_place(w.dest_map),
        })
    names = [d["name"] for d in doors]
    assert len(names) == len(set(names)), [n for n in names if names.count(n) > 1]
    places = {}
    for c, v in data.constants.items():
        if c.startswith("MAP_") and isinstance(v, int) and c not in ("MAP_DYNAMIC", "MAP_UNDEFINED", "MAP_GROUPS_COUNT") and v < 0x10000:
            places.setdefault(f"{v >> 8}.{v & 0xFF}", emerald_place(c))
    return doors, problems, {"maps": places}


def emerald_location_places(logic):
    """Every item location -> its room on the run map: the map its AP region is on."""
    from worlds.pokemon_emerald.data import data
    region_map = {name: r.parent_map.name for name, r in data.regions.items()}
    return {loc["name"]: emerald_place(region_map[loc["region"]]) for loc in logic["locations"]
            if loc["id"] is not None and loc["region"] in region_map}


def frlg_location_places(logic):
    """Every item location -> its room on the run map: the map its AP region is on."""
    from worlds.pokemon_frlg.data import data
    region_map = {r.name: getattr(r.parent_map, "name", r.parent_map) for r in data.regions.values()}
    out = {}
    for loc in logic["locations"]:
        if loc["id"] is None:
            continue
        # The PC isn't on a map in AP's data; it's upstairs at home.
        m = region_map.get(loc["region"]) or ("MAP_PALLET_TOWN_PLAYERS_HOUSE_2F" if loc["region"] == "Player's PC" else None)
        if m:
            out[loc["name"]] = frlg_place(m)
    return out


# ALttP overworld: big areas (2x2 screens) by their first screen; the rest are 1 screen.
# From the ROM's area size table (JP 1.0 0x1273B, same in both worlds).
ALTTP_BIG_AREAS = {0x00, 0x03, 0x05, 0x18, 0x1B, 0x1E, 0x30, 0x35}


def alttp_area_of_screen(screen: int) -> int:
    world, s = screen & 0x40, screen & 0x3F
    for big in ALTTP_BIG_AREAS:
        if s in (big, big + 1, big + 8, big + 9):
            return world | big
    return screen


def alttp_location_places(preset: Path, logic, pack):
    """Every item location -> its room. Inside caves/dungeons: the place behind the
    door you come in by (AP's region graph, walked back to the overworld). On the
    overworld: the area the tracker pack's pin is in (AP has one big region per
    world, so it can't tell)."""
    import struct
    from worlds.AutoWorld import AutoWorldRegister
    from worlds.alttp.SubClasses import LTTPRegionType
    from test.general import setup_multiworld
    options = json.loads((preset / "options.json").read_text())
    mw = setup_multiworld(AutoWorldRegister.world_types[ALTTP], ("generate_early", "create_regions", "create_items",
                                                              "set_rules", "connect_entrances"), seed=1, options=options)
    import worlds.alttp.EntranceShuffle as ES
    door_names = {n for n in ES.door_addresses if not n.startswith("Inverted")}
    places = {}
    world_locs = []
    for loc in mw.get_locations(1):
        if loc.address is None:
            continue
        r = loc.parent_region
        if r.type in (LTTPRegionType.Cave, LTTPRegionType.Dungeon):
            # Every overworld door into it, nearest first; walk-in doors beat holes.
            seen, todo, found = {r}, [r], []
            while todo:
                cur = todo.pop(0)
                for e in cur.entrances:
                    if e.name in door_names and e.parent_region.type in (LTTPRegionType.LightWorld, LTTPRegionType.DarkWorld):
                        found.append(e.name)
                    elif e.parent_region not in seen and e.parent_region.type in (LTTPRegionType.Cave, LTTPRegionType.Dungeon):
                        seen.add(e.parent_region)
                        todo.append(e.parent_region)
            is_drop = lambda n: any(w in n for w in ("Drop", "Hole", "Grave", "Tree"))
            found.sort(key=is_drop)  # stable: nearest walk-in door first
            place = alttp_inside_place(found[0]) if found else None
            if place:
                places[loc.name] = place
                continue
        world_locs.append(loc)

    unplaced = []
    if pack:
        from poptracker import load_pack, pins_by_location
        maps, pins, mapping = load_pack(pack)
        by_loc = pins_by_location(pins, mapping)
        size = {}
        for name in ("Lightworld", "Darkworld"):
            png = (pack / maps[name]["img"].lstrip("/")).read_bytes()
            size[name] = struct.unpack(">I", png[16:20])[0]  # PNG width
        for loc in world_locs:
            pin = next((p for p in by_loc.get(loc.address, []) if p["map"] in size), None)
            if pin is None:
                unplaced.append(loc.name)
                continue
            cell = size[pin["map"]] / 8
            screen = int(pin["y"] // cell) * 8 + int(pin["x"] // cell) + (0x40 if pin["map"] == "Darkworld" else 0)
            area = alttp_area_of_screen(screen)
            if area in ALTTP_AREAS:
                places[loc.name] = ALTTP_AREAS[area]
            else:
                unplaced.append(f"{loc.name} (area {area:#04x})")
    else:
        unplaced = [l.name for l in world_locs]
    return places, unplaced


def main() -> None:
    game, preset = sys.argv[1], Path(sys.argv[2])
    pack = Path(sys.argv[sys.argv.index("--tracker") + 1]) if "--tracker" in sys.argv else None
    logic = json.loads((preset / "logic.json").read_text())
    if game == EMERALD:
        import bsdiff4
        import pkgutil
        rom = Path(sys.argv[sys.argv.index("--rom") + 1]).read_bytes()
        rom = bsdiff4.patch(rom, pkgutil.get_data("worlds.pokemon_emerald", "data/base_patch.bsdiff4"))
        doors, problems, places = export_emerald(logic, rom)
        places["locations"] = emerald_location_places(logic)
    else:
        doors, problems, places = (export_frlg if game == FRLG else export_alttp)(logic)
    if game == FRLG:
        places["locations"] = frlg_location_places(logic)
    elif game == EMERALD:
        pass
    else:
        places["locations"], unplaced = alttp_location_places(preset, logic, pack)
        if unplaced:
            problems.append(f"{len(unplaced)} overworld locations without a room (give --tracker <ALttP pack>): {unplaced}")
    # An overworld area named like a dungeon/cave would be the same room on the map.
    inside = {d["inside_place"] for d in doors} | set(places.get("rooms", {}).values())
    clash = {n for n in places.get("areas", {}).values() if n in inside}
    if clash:
        problems.append(f"overworld names clash with insides: {sorted(clash)}")
    for p in problems:
        print("  note:", p)
    out = {"format": 1, "game": game, "doors": doors, "places": places,
           # Start-region exits that only exist when you start in this game
           # (FRLG's new game drops you in Pallet Town; arriving by door doesn't).
           "drop_start_exits": ["Start Game"] if game in (FRLG, EMERALD) else []}
    if game == EMERALD:
        # sWarpDestination in AP's Emerald (map group, map number, warp id, x, y):
        # found by watching RAM while taking a door, checked on every door by
        # examples/gen3doors.rs.
        out["runtime"] = {"warp_destination": 0x02032568}
    if game == FRLG:
        # sWarpDestination: where the warp that's starting goes (map group, map
        # number, warp id, x, y). Not in AP's symbol list; found by watching RAM
        # while taking a door in FireRed v1.0 (just after gLastUsedWarp, as in the
        # pokefirered decomp) and checked on every door by examples/fdoors.rs.
        out["runtime"] = {"warp_destination": 0x02032060}
    (preset / "doors.json").write_text(json.dumps(out, indent=1))
    kinds = {k: sum(1 for d in doors if d["type"] == k) for k in ("building", "dungeon")}
    print(f"wrote {preset / 'doors.json'}: {len(doors)} doors {kinds}")


if __name__ == "__main__":
    main()
