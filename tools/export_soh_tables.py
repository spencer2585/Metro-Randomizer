"""Export the Ship of Harkinian tables the app needs, read from a SoH source checkout.

    python tools/export_soh_tables.py <soh-checkout> modules/oot_soh/soh_tables.json

The checkout must be the SoH version the app targets (9.3.2 "Dewey Charlie"): item ids,
check names and flags change between versions.

Output:
  version       SoH build version string the spoiler file must carry
  items         English item name -> RandomizerGet id (for `give_item randomizer <id>`
                and to check that every name we write into a spoiler exists)
  locations     full spoiler name -> {rc, quest, vanilla, price, check}
                check = {type, scene, flag, params}: the flag SoH sets when the check is
                collected, matched the way soh/Enhancements/randomizer/hook_handlers.cpp
                (GetRandomizerCheckFromFlag / ...FromSceneFlag) matches it
  scenes        SCENE_* name -> number
"""
import json
import re
import sys
from pathlib import Path


def split_args(s):
    """Split a C argument list on top-level commas."""
    out, depth, cur, quote = [], 0, "", None
    i = 0
    while i < len(s):
        c = s[i]
        if quote:
            cur += c
            if c == "\\":
                cur += s[i + 1]
                i += 1
            elif c == quote:
                quote = None
        elif c in "\"'":
            quote = c
            cur += c
        elif c in "({[":
            depth += 1
            cur += c
        elif c in ")}]":
            depth -= 1
            cur += c
        elif c == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += c
        i += 1
    if cur.strip():
        out.append(cur.strip())
    return out


def rando_enum(path, name):
    text = Path(path).read_text()
    body = text[text.index(f"RANDO_ENUM_BEGIN({name})"):]
    body = body[: body.index("RANDO_ENUM_END")]
    return re.findall(r"RANDO_ENUM_ITEM\((\w+)\)", body)


class Defines:
    """Object-like #defines from C headers, evaluated on demand."""

    def __init__(self, *paths):
        self.raw = {}
        for p in paths:
            text = Path(p).read_text().replace("\\\n", " ")
            for m in re.finditer(r"^\s*#define\s+(\w+)(\([^)]*\))?\s+(.*?)\s*(?://.*)?$", text, re.M):
                if m.group(2):
                    self.raw[m.group(1)] = (m.group(2)[1:-1].split(","), m.group(3))
                else:
                    self.raw[m.group(1)] = m.group(3)
        self.values = {}

    def eval(self, expr):
        expr = expr.strip()
        # function-like macros: NAME(args)
        def call(m):
            name, args = m.group(1), split_args(m.group(2))
            params, body = self.raw[name]
            for p, a in zip(params, args):
                body = re.sub(rf"\b{p.strip()}\b", f"({a})", body)
            return f"({body})"
        for _ in range(10):
            new = re.sub(r"\b(\w+)\(([^()]*)\)",
                         lambda m: call(m) if isinstance(self.raw.get(m.group(1)), tuple) else m.group(0), expr)
            if new == expr:
                break
            expr = new
        def ident(m):
            word = m.group(0)
            if re.fullmatch(r"0[xX][0-9a-fA-F]+|\d+", word):
                return word
            if word in self.values:
                return str(self.values[word])
            if isinstance(self.raw.get(word), str):
                v = self.eval(self.raw[word])
                self.values[word] = v
                return str(v)
            raise KeyError(word)
        py = re.sub(r"\b\w+\b", ident, expr)
        return int(eval(py, {"__builtins__": {}}))


def main(soh, out):
    soh = Path(soh)
    rando = soh / "soh/soh/Enhancements/randomizer"
    enums = rando / "randomizerEnums"

    rc_names = rando_enum(enums / "RandomizerCheck.h", "RandomizerCheck")
    rg_names = rando_enum(enums / "RandomizerGet.h", "RandomizerGet")
    rand_inf = rando_enum(enums / "RandomizerInf.h", "RandomizerInf")
    areas = rando_enum(enums / "RandomizerMiscEnums.h", "RandomizerCheckArea")
    rg_id = {n: i for i, n in enumerate(rg_names)}
    rc_id = {n: i for i, n in enumerate(rc_names)}

    scenes = re.findall(r"DEFINE_SCENE\(\w+,\s*\w+,\s*(\w+),", (soh / "soh/include/tables/scene_table.h").read_text())
    scene_id = {n: i for i, n in enumerate(scenes)}
    scene_id["SCENE_ID_MAX"] = len(scenes)

    defines = Defines(soh / "soh/include/z64save.h")
    defines.values.update(scene_id)
    defines.values.update({n: i for i, n in enumerate(rand_inf)})
    defines.values["RAND_INF_MAX"] = len(rand_inf)

    # area prefixes (util.cpp rcareaPrefixes, in RandomizerCheckArea order)
    util = (soh / "soh/soh/util.cpp").read_text()
    block = util[util.index("rcareaPrefixes = {"):]
    prefixes = re.findall(r'"([^"]*)"', block[: block.index("};")])
    prefix = dict(zip(areas, prefixes))

    # scene -> area (location.cpp GetAreaFromScene)
    loc_cpp = (rando / "location.cpp").read_text()
    body = loc_cpp[loc_cpp.index("RandomizerCheckArea GetAreaFromScene"):]
    body = body[: body.index("\n}\n")]
    scene_area, pending = {}, []
    for tok in re.finditer(r"case (\w+):|return (\w+);", body):
        if tok.group(1):
            pending.append(tok.group(1))
        else:
            for s in pending:
                scene_area[s] = tok.group(2)
            pending = []

    # items: English names
    items_src = (rando / "item_list.cpp").read_text()
    items = {}
    for m in re.finditer(r"itemTable\[(RG_\w+)\]\s*=\s*Item\((.*?)\);", items_src, re.S):
        args = split_args(m.group(2))
        names = re.findall(r'"((?:[^"\\]|\\.)*)"', args[1])
        if names:
            items[names[0].replace('\\"', '"')] = rg_id[m.group(1)]
    rg_to_name = {v: k for k, v in items.items()}

    # locations
    # location_list.cpp plus the Shuffle*.cpp files that add their own (songs, ...)
    src = "\n".join(p.read_text() for p in sorted(rando.rglob("*.cpp")) if "locationTable[RC_" in p.read_text())
    locations = {}
    for m in re.finditer(r"locationTable\[(RC_\w+)\]\s*=\s*Location::(\w+)\((.*?)\);\s*\n", src, re.S):
        rc, kind, args = m.group(1), m.group(2), split_args(m.group(3))
        if kind not in ("Base", "Chest", "Collectable", "GSToken"):
            continue
        quest = args[1]
        a = args[2:]
        if kind == "GSToken":
            area = a[0] if a[0].startswith("RCAREA_") else None
            if area:
                a = a[1:]
            scene, params, flag, short = a[0], a[1], a[2], a[3]
            skull_scene = a[5] if len(a) > 5 else scene
            check = {"type": "GOLD_SKULLTULA", "scene": defines.eval(skull_scene), "flag": defines.eval(flag)}
            vanilla, spoiler_name, price = "RG_GOLD_SKULLTULA_TOKEN", None, 0
        else:
            a = a[1:]  # check type
            area = a[0] if a[0].startswith("RCAREA_") else None
            if area:
                a = a[1:]
            actor, scene, params = a[0], a[1], a[2]
            rest = a[3:]
            flag = None
            if kind in ("Chest", "Collectable") and not rest[0].startswith('"'):
                flag, rest = rest[0], rest[1:]
            short = rest[0]
            spoiler_name = rest[1] if len(rest) > 1 and rest[1].startswith('"') else None
            if spoiler_name:
                rest = rest[1:]
            vanilla = rest[2]
            extra = rest[3:]
            price = 0
            check = None
            if flag is not None:
                check = {"type": "CHEST" if kind == "Chest" else "COLLECTABLE",
                         "scene": defines.eval(scene), "flag": defines.eval(flag)}
            for e in extra:
                cm = re.match(r"SpoilerCollectionCheck::(\w+)\((.*)\)$", e)
                cc = re.match(r"SpoilerCollectionCheck\((\w+),\s*(.*)\)$", e)
                if cm:
                    kind_c, cargs = cm.group(1), split_args(cm.group(2))
                    ctype = {"ItemGetInf": "ITEM_GET_INF", "EventChkInf": "EVENT_CHK_INF", "InfTable": "INF_TABLE",
                             "Collectable": "COLLECTABLE", "Chest": "CHEST", "RandomizerInf": "RANDOMIZER_INF"}[kind_c]
                    if len(cargs) == 2:
                        check = {"type": ctype, "scene": defines.eval(cargs[0]), "flag": defines.eval(cargs[1])}
                    else:
                        check = {"type": ctype, "scene": 0xFF if ctype in ("EVENT_CHK_INF", "INF_TABLE") else 0,
                                 "flag": defines.eval(cargs[0])}
                elif cc:
                    cargs = split_args(cc.group(2))
                    check = {"type": cc.group(1).replace("SPOILER_CHK_", ""), "scene": defines.eval(cargs[0]),
                             "flag": defines.eval(cargs[1])}
            if len(extra) >= 3 and re.fullmatch(r"\d+", extra[2]):
                price = int(extra[2])
        area = area or scene_area.get(scene)
        if spoiler_name:
            name = json.loads(spoiler_name)
        elif area in prefix:
            name = prefix[area] + " " + json.loads(short)
        else:
            continue  # internal pseudo-locations (no area)
        if check is not None:
            try:
                check["params"] = defines.eval(params) if kind == "GSToken" else None
            except KeyError:
                check["params"] = None
            if check["params"] is None:
                del check["params"]
        locations[name] = {
            "rc": rc_id[rc],
            "quest": quest.replace("RCQUEST_", "").lower(),
            "vanilla": rg_to_name.get(rg_id[vanilla]),
            **({"price": price} if price else {}),
            **({"check": check} if check else {}),
        }

    # merchants that SoH stocks with a different item than the location's vanilla one
    # when merchant shuffle is off (item_pool.cpp)
    for name, item in (("Kak Granny's Shop", "Blue Potion Refill"), ("Wasteland Carpet Salesman", "Bombchus (10)")):
        locations[name]["unshuffled"] = item

    # FlagType (the numbers Sail's flag hooks and SetFlag effects use)
    player_h = (soh / "soh/include/z64player.h").read_text()
    body = player_h[player_h.index("typedef enum FlagType {"):]
    body = body[body.index("{") + 1 : body.index("}")]
    flag_types = {n: i for i, n in enumerate(re.findall(r"(FLAG_\w+)", body))}
    if flag_types.get("FLAG_NONE") != 0:
        sys.exit("FlagType doesn't start with FLAG_NONE: check z64player.h")

    data = {
        "format": 1,
        "soh_version": "Dewey Charlie (9.3.2)",
        "git_commit": "682e269",
        "items": dict(sorted(items.items())),
        "locations": dict(sorted(locations.items())),
        "scenes": {n: i for i, n in enumerate(scenes)},
        "flag_types": flag_types,
    }
    Path(out).write_text(json.dumps(data, indent=1, ensure_ascii=False))
    print(f"{len(items)} items, {len(locations)} locations, {len(scenes)} scenes -> {out}")


if __name__ == "__main__":
    main(*sys.argv[1:3])
