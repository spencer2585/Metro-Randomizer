"""
Read a PopTracker pack (the folder): its maps, its map pins and which AP
locations each pin holds. Used by export_doors.py (ALttP overworld items: which
area each is in). The app reads packs itself at runtime (src-tauri/src/tracker.rs)
the same way.

PopTracker JSON allows // comments and trailing commas; we strip those.

Pins: every node in locations/**/*.json that has map_locations. A node's path is
its parents' names joined with "/" (e.g. "Lightworld/Kakariko Well"); its
sections are "<path>/<section name>", or a "ref" to another section's path.
location_mapping.lua maps AP location ids to section paths ("@Lightworld/...").
"""

import json
import re
from pathlib import Path


def loads_lenient(text: str):
    out, i, n, in_str = [], 0, len(text), False
    while i < n:
        c = text[i]
        if in_str:
            out.append(c)
            if c == "\\" and i + 1 < n:
                out.append(text[i + 1])
                i += 1
            elif c == '"':
                in_str = False
        elif c == '"':
            in_str = True
            out.append(c)
        elif text.startswith("//", i):
            while i < n and text[i] != "\n":
                i += 1
            continue
        elif text.startswith("/*", i):
            i = text.find("*/", i) + 2
            continue
        else:
            out.append(c)
        i += 1
    s = re.sub(r",(\s*[\]}])", r"\1", "".join(out))
    return json.loads(s)


def load_pack(pack: Path):
    pack = Path(pack)
    maps = {}
    for f in sorted((pack / "maps").glob("*.json")):
        for m in loads_lenient(f.read_text(encoding="utf-8-sig")):
            maps.setdefault(m["name"], m)
    pins = []

    def walk(node, path):
        name = node.get("name", "")
        p = f"{path}/{name}" if path else name
        sections = []
        for s in node.get("sections", []):
            if "ref" in s:
                sections.append(s["ref"])
            else:
                sections.append(f'{p}/{s.get("name", "")}')
        for ml in node.get("map_locations", []):
            pins.append({"map": ml["map"], "x": ml["x"], "y": ml["y"], "name": name, "sections": sections})
        for c in node.get("children", []):
            walk(c, p)

    for f in sorted((pack / "locations").rglob("*.json")):
        for top in loads_lenient(f.read_text(encoding="utf-8-sig")):
            walk(top, "")

    mapping = {}
    lua = (pack / "scripts" / "autotracking" / "location_mapping.lua").read_text(encoding="utf-8-sig")
    for m in re.finditer(r"\[\s*(\d+)\s*\]\s*=\s*\{(.*?)\}", lua, re.S):
        paths = [s[1:] for s in re.findall(r'"([^"]*)"', m.group(2)) if s.startswith("@")]
        if paths:
            mapping[int(m.group(1))] = paths
    return maps, pins, mapping


def pins_by_location(pins, mapping):
    """AP location id -> pins showing it."""
    by_section = {}
    for p in pins:
        for s in p["sections"]:
            by_section.setdefault(s, []).append(p)
    return {lid: [p for s in paths for p in by_section.get(s, [])] for lid, paths in mapping.items()}
