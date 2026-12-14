"""
Make a preset's tracker.json from a PopTracker pack, for the run map's room view
(click a room: its real map, with a pin on every item location, coloured by our
logic). Run export_doors.py first: doors.json says which room each location is in.

    python export_tracker.py <pack dir> <preset dir> [--named-maps]

--named-maps: a room with a map of its own name gets that map whole (SoH's pack has one
map per area and dungeon, with the area's interiors and grottos pinned on it too).

tracker.json has:
  pack:  the pack's folder name; the app looks for it in the project's trackers/
         folder (images are read from there at runtime, never copied)
  maps:  map name -> image path (in the pack) and size
  pins:  map, x, y (pin centre, image pixels) and the AP locations at it
  rooms: room -> the maps to show for it, each with an optional crop box

Which maps a room gets: the maps its locations have pins on. A map with pins for
this room only is shown whole (FireRed has a map for every house); otherwise the
most specific map (fewest other rooms on it) is cropped to this room's pins.
Variants of the same map for other tracker settings (ER, "reduced") are skipped,
except ALttP's cave interiors, which only exist as ER maps.
"""

import json
import struct
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from poptracker import load_pack  # noqa: E402

def skip_map(name: str) -> bool:
    """Setting variants of maps we already have ("_er" = entrance-rando layouts,
    "reduced" = smaller copies); ALttP's cave interiors only come as "_caves_er"."""
    n = name.lower()
    return "reduced" in n or (n.endswith("_er") and "caves" not in n)
MARGIN = 48


def png_size(path: Path):
    """Width and height of a PNG or JPEG (SoH's pack uses JPEGs)."""
    data = path.read_bytes()
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return struct.unpack(">II", data[16:24])
    i = 2  # JPEG: find the start-of-frame segment
    while i + 9 < len(data):
        if data[i] != 0xFF:
            i += 1
            continue
        marker = data[i + 1]
        length = struct.unpack(">H", data[i + 2:i + 4])[0]
        if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):
            h, w = struct.unpack(">HH", data[i + 5:i + 9])
            return w, h
        i += 2 + length
    raise ValueError(f"can't read the size of {path}")


def main() -> None:
    pack, preset = Path(sys.argv[1]), Path(sys.argv[2])
    maps, pins, mapping = load_pack(pack)
    logic = json.loads((preset / "logic.json").read_text())
    places = json.loads((preset / "doors.json").read_text())["places"]
    room_of = places["locations"]
    # Overworld rooms (ALttP areas) get the world map, not the cave interiors one.
    overworld = set(places.get("areas", {}).values())
    name_of = {}
    for l in logic["locations"]:
        for i in (l["id"] if isinstance(l["id"], list) else [l["id"]]):
            if i is not None:
                name_of[i] = l["name"]

    # Section path -> our location names. A location can be in a few sections
    # (ALttP: on the overworld and in the dungeon's own map); one in lots of them
    # is the same thing everywhere (FireRed's PC item, in every PC) and keeps its first.
    locs_of_section = {}
    for lid, paths in mapping.items():
        if lid in name_of:
            for p in (paths if len(paths) <= 3 else paths[:1]):
                locs_of_section.setdefault(p, set()).add(name_of[lid])

    used_pins = []
    for p in pins:
        if p["map"] not in maps or skip_map(p["map"]):
            continue
        locs = sorted({n for s in p["sections"] for n in locs_of_section.get(s, ())})
        if locs:
            used_pins.append({"map": p["map"], "x": p["x"], "y": p["y"], "label": p["name"], "locations": locs})

    # Rooms on each map, and each room's pins per map.
    rooms_on_map, room_pins = {}, {}
    for p in used_pins:
        for n in p["locations"]:
            r = room_of.get(n)
            if r:
                rooms_on_map.setdefault(p["map"], set()).add(r)
                room_pins.setdefault(r, {}).setdefault(p["map"], []).append(p)

    sizes = {}
    order = list(maps)

    def size(m):
        if m not in sizes:
            sizes[m] = png_size(pack / maps[m]["img"].lstrip("/"))
        return sizes[m]

    # --named-maps (SoH): a room with a map of its own name (an overworld area, a
    # dungeon) gets that map whole, even with other rooms' pins on it.
    def norm(n):
        return "".join(c for c in n.lower().replace("'s ", " ") if c.isalnum())
    by_name = {norm(m): m for m in maps if not skip_map(m)} if "--named-maps" in sys.argv else {}

    rooms = {}
    for r, by_map in room_pins.items():
        named = by_name.get(norm(r))
        if named and named in by_map:
            rooms[r] = [{"map": named, "crop": None}]
            continue
        own = [m for m in by_map if rooms_on_map[m] == {r}]
        if own:
            rooms[r] = [{"map": m, "crop": None} for m in sorted(own, key=order.index)]
            continue
        cands = [m for m in by_map if not (r in overworld and "caves" in m.lower())] or list(by_map)
        best = min(cands, key=lambda m: (len(rooms_on_map[m]), -len(by_map[m]), order.index(m)))
        w, h = size(best)
        xs = [p["x"] for p in by_map[best]]
        ys = [p["y"] for p in by_map[best]]
        # At least 256 px across, so a lone pin still shows its surroundings.
        cx, cy = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
        half_w = max((max(xs) - min(xs)) / 2 + MARGIN, 128)
        half_h = max((max(ys) - min(ys)) / 2 + MARGIN, 128)
        crop = [max(0, int(cx - half_w)), max(0, int(cy - half_h)), min(w, int(cx + half_w)), min(h, int(cy + half_h))]
        if (crop[2] - crop[0]) * (crop[3] - crop[1]) > 0.6 * w * h:
            crop = None
        rooms[r] = [{"map": best, "crop": crop}]

    shown = {e["map"] for v in rooms.values() for e in v}
    out = {
        "format": 1,
        "pack": pack.name,
        "maps": {m: {"img": maps[m]["img"].lstrip("/"), "size": list(size(m))} for m in sorted(shown, key=order.index)},
        "pins": [p for p in used_pins if p["map"] in shown],
        "rooms": rooms,
    }
    (preset / "tracker.json").write_text(json.dumps(out, indent=1))
    placed = {n for p in out["pins"] for n in p["locations"]}
    print(f"wrote {preset / 'tracker.json'}: {len(out['maps'])} maps, {len(out['pins'])} pins, "
          f"{len(placed)}/{len(set(name_of.values()))} locations on a map, {len(rooms)} rooms with maps")
    missing = sorted(set(name_of.values()) - placed)
    if missing:
        print("  not on any map:", missing[:20], "..." if len(missing) > 20 else "")


if __name__ == "__main__":
    main()
