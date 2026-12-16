"""
Super Metroid logic from sm-json-data (room-by-room, every door), for a skill preset.

    python export_sm_logic.py <sm-json-data dir> <preset dir> [--ap <Archipelago dir>]

Reads the preset's skill.json (which techs and notable strats the player is expected
to know, damage leniency) and patch.json (AP's location list), and writes:

  logic.json  regions, locations, items and rules in Metro's format (format 2),
  doors.json  every door/elevator transition as a shufflable door (format 1).

How the conversion works (see DESIGN.md "Super Metroid"):

  * Region = (room, node, obstacles cleared since entering the room). Rooms without
    obstacles only have the empty set. A door node also has an "(enter)" region
    (where arriving through the door puts you) and an "(exit)" region (standing in
    the open doorway); the transition itself is an exit from "(exit)" to the other
    room's "(enter)", which is what door shuffle rewires.
  * A strat is an edge (from node, S) -> (to node, S + cleared - reset). Strats that
    depend on how you entered or will leave (entrance/exit conditions other than
    "normally"), on carrying shinecharge/flash suit/blue suit, G-mode, R-mode,
    resetting the room, or remote item collection are left out. That only makes the
    logic stricter.
  * Requirements are turned into AND/OR of items, flags and counts:
      - techs/notables: kept only if the preset enables them (with their own requires);
      - ammo: total shots per type in a strat -> packs of 5;
      - damage (enemies, spikes, heat, lava, acid, ...): summed per strat, per suit
        (none / Varia / Gravity / both), times the preset's leniency; heat without a
        suit needs canHeatRun. Becomes "suit and enough Energy + Reserve Tanks";
      - enemy kills: each valid weapon's shots from enemy HP and damage multipliers;
        bosses add the preset's boss energy;
      - resources that need state tracking (energy at most, refills, ...) are either
        free (when they only cost) or impossible (when they need a state).
  * Game flags (bosses, Maridia tube, ...) are events. f_ZebesAwake is an event too
    (set by the killEnemies gray doors that yield it).
  * Goal: f_DefeatedMotherBrain. The escape isn't in logic: once Mother Brain is
    dead, doors go back to vanilla for the escape (the session does that).
  * Ceres is left out (AP's ROM starts at the Landing Site).
"""

import argparse
import glob
import itertools
import json
import math
import os
import sys
from pathlib import Path

# sm-json-data item -> AP item name
ITEMS = {
    "Morph": "Morph Ball", "Bombs": "Bomb", "SpringBall": "Spring Ball", "HiJump": "Hi-Jump Boots",
    "SpaceJump": "Space Jump", "ScrewAttack": "Screw Attack", "SpeedBooster": "Speed Booster",
    "Varia": "Varia Suit", "Gravity": "Gravity Suit", "Grapple": "Grappling Beam", "XRayScope": "X-Ray Scope",
    "Charge": "Charge Beam", "Ice": "Ice Beam", "Wave": "Wave Beam", "Spazer": "Spazer", "Plasma": "Plasma Beam",
    "Missile": "Missile", "Super": "Super Missile", "PowerBomb": "Power Bomb", "ETank": "Energy Tank",
    "ReserveTank": "Reserve Tank",
}
AMMO = ("Missile", "Super", "PowerBomb")
LIMIT = 400  # max alternatives kept per requirement


class Never(Exception):
    pass


# ---------------------------------------------------------------- clauses
# A clause is one way to meet a requirement: (atoms, ammo shots (m, s, pb), damage per
# suit (none, varia, gravity, both), heat frames (protected by either suit),
# gravityless heat frames (only Varia protects), capacity needs (m, s, pb packs, etanks, reserves)).

def clause(atoms=(), ammo=(0, 0, 0), dmg=(0, 0, 0, 0), heat=0, heat_gl=0, cap=(0, 0, 0, 0, 0)):
    return (frozenset(atoms), tuple(ammo), tuple(dmg), heat, heat_gl, tuple(cap))


TRUE = [clause()]


def c_and(a, b):
    return (a[0] | b[0], tuple(x + y for x, y in zip(a[1], b[1])), tuple(x + y for x, y in zip(a[2], b[2])),
            a[3] + b[3], a[4] + b[4], tuple(max(x, y) for x, y in zip(a[5], b[5])))


def dominates(a, b):
    """a is at least as easy as b."""
    return (a[0] <= b[0] and all(x <= y for x, y in zip(a[1], b[1])) and all(x <= y for x, y in zip(a[2], b[2]))
            and a[3] <= b[3] and a[4] <= b[4] and all(x <= y for x, y in zip(a[5], b[5])))


def prune(cs):
    cs = list(dict.fromkeys(cs))
    cs.sort(key=lambda c: (len(c[0]), sum(c[1]), sum(c[2]), c[3] + c[4], sum(c[5])))
    out = []
    for c in cs:
        if not any(dominates(o, c) for o in out):
            out.append(c)
    if len(out) > LIMIT:
        out = out[:LIMIT]
    return out


def dnf_and(a, b):
    return prune([c_and(x, y) for x in a for y in b])


def dnf_or(a, b):
    return prune(a + b)


# ---------------------------------------------------------------- data
class Data:
    def __init__(self, root: Path, skill: dict):
        self.root = root
        self.skill = skill
        load = lambda p: json.loads((root / p).read_text())
        h = load("helpers.json")
        self.helpers = {x["name"]: x["requires"] for c in h["helperCategories"] for x in c["helpers"]}
        t = load("tech.json")
        self.techs = {}

        def walk(ts):
            for x in ts:
                self.techs[x["name"]] = x
                walk(x.get("extensionTechs", []))

        for c in t["techCategories"]:
            walk(c["techs"])
        items = load("items.json")
        self.flags = set(items["gameFlags"])
        n = load("numerics.json")
        self.numerics = {x["name"]: x["value"] for c in n["numericCategories"] for x in c["numerics"]}
        self.enemies = {e["name"]: e for e in load("enemies/main.json")["enemies"]}
        for f in sorted(glob.glob(str(root / "enemies" / "bosses" / "*.json"))):
            for e in json.loads(Path(f).read_text()).get("enemies", []):
                self.enemies[e["name"]] = e
        w = load("weapons/main.json")
        self.weapons = {x["name"]: x for x in w["weapons"]}
        self.enabled = set(skill["techs"])
        self.notables = {(r, n) for r, n in skill["notables"]}
        self.tech_cache = {}
        self.helper_cache = {}

    def num(self, v):
        if isinstance(v, (int, float)):
            return v
        if isinstance(v, str):
            return self.num(self.numerics[v])
        if "add" in v:
            return sum(self.num(x) for x in v["add"])
        if "mul" in v:
            return math.prod(self.num(x) for x in v["mul"])
        raise ValueError(f"numeric {v}")


# ---------------------------------------------------------------- requirements
class Ctx:
    """Room context for one requirement."""

    def __init__(self, data: Data, room: dict, unlock_of):
        self.d = data
        self.room = room
        self.unlock_of = unlock_of  # node id -> DNF to unlock that door

    def req(self, r):
        """A requirement list (AND) -> DNF. Raises Never if impossible."""
        out = TRUE
        for x in r:
            out = dnf_and(out, self.el(x))
            if not out:
                raise Never()
        return out

    def safe(self, r):
        try:
            return self.req(r)
        except Never:
            return []

    def el(self, x):
        d = self.d
        if isinstance(x, list):
            return self.req(x)
        if isinstance(x, str):
            if x == "free":
                return TRUE
            if x == "never":
                raise Never()
            if x == "PowerBeam":
                return TRUE
            if x in ITEMS:
                return [clause([ITEMS[x]])]
            if x in d.flags:
                if x == "f_ZebesSetAblaze" or x in ("f_BeatSuperMetroid", "f_AnimalsSaved"):
                    raise Never()
                return [clause([x])]
            if x in d.helpers:
                if x not in d.helper_cache:
                    try:
                        d.helper_cache[x] = self.req(d.helpers[x])
                    except Never:
                        d.helper_cache[x] = []
                    except RecursionError:
                        d.helper_cache[x] = []
                if not d.helper_cache[x]:
                    raise Never()
                return d.helper_cache[x]
            if x in d.techs:
                return self.tech(x, True)
            raise ValueError(f"unknown requirement {x!r} in {self.room['name']}")
        if not isinstance(x, dict) or len(x) != 1:
            raise ValueError(f"bad requirement {x!r}")
        (k, v), = x.items()
        if k == "and":
            return self.req(v)
        if k == "or":
            out = []
            for y in v:
                try:
                    out = dnf_or(out, self.el(y))
                except Never:
                    pass
            if not out:
                raise Never()
            return out
        if k == "not":
            if v == "f_ZebesSetAblaze":
                return TRUE  # never in logic (escape isn't modelled)
            raise Never()
        if k == "tech":
            return self.tech(v, False)
        if k == "notable":
            if (self.room["name"], v) in d.notables:
                return TRUE
            raise Never()
        if k in ("ammo",):
            return [self.ammo(v["type"], d.num(v["count"]))]
        if k in ("ammoDrain", "refill", "partialRefill", "cycleFrames", "simpleCycleFrames", "resourceAtMost",
                 "noFlashSuit", "noBlueSuit", "disableEquipment"):
            if k == "disableEquipment" and "canDisableEquipment" not in d.enabled:
                raise Never()
            return TRUE
        if k in ("resourceCapacity", "resourceAvailable"):
            out = clause()
            for r in v:
                out = c_and(out, self.capacity(r["type"], d.num(r["count"])))
            return [out]
        if k == "resourceConsumed":
            e = sum(d.num(r["count"]) for r in v)
            return [clause(dmg=(e, e, e, e))]
        if k == "enemyDamage":
            en = d.enemies[v["enemy"]]
            base = next((a["baseDamage"] for a in en.get("attacks", []) if a["name"] == v["type"]), None)
            if base is None:
                raise ValueError(f"no attack {v['type']} for {v['enemy']}")
            e = base * d.num(v["hits"])
            return [clause(dmg=(e, e / 2, e / 4, e / 4))]
        per_hit = {"spikeHits": (60, 30, 15), "thornHits": (16, 8, 4), "electricityHits": (30, 15, 7),
                   "hibashiHits": (30, 15, 7), "samusEaterCycles": (16, 8, 4)}
        if k in per_hit:
            n = d.num(v)
            p, va, g = per_hit[k]
            return [clause(dmg=(p * n, va * n, g * n, g * n))]
        if k in ("heatFrames", "simpleHeatFrames"):
            return [clause(heat=d.num(v))]
        if k == "heatFramesWithEnergyDrops":
            return [clause(heat=d.num(v["frames"]))]
        if k == "gravitylessHeatFrames":
            return [clause(heat_gl=d.num(v))]
        if k == "suitlessHeatFrames":
            raise Never()
        if k in ("lavaFrames", "lavaFramesWithEnergyDrops"):
            f = d.num(v["frames"] if isinstance(v, dict) else v)
            return [clause(dmg=(f / 2, f / 4, 0, 0))]
        if k == "gravitylessLavaFrames":
            f = d.num(v)
            return [clause(dmg=(f / 2, f / 4, f / 2, f / 4))]
        if k == "acidFrames":
            f = d.num(v)
            return [clause(dmg=(1.5 * f, 0.75 * f, 0.375 * f, 0.375 * f))]
        if k == "gravitylessAcidFrames":
            f = d.num(v)
            return [clause(dmg=(1.5 * f, 0.75 * f, 1.5 * f, 0.75 * f))]
        if k == "metroidFrames":
            f = d.num(v)
            return [clause(dmg=(0.75 * f, 0.375 * f, 0.1875 * f, 0.1875 * f))]
        if k == "draygonElectricityFrames":
            f = d.num(v)
            return [clause(dmg=(f, f / 2, f / 4, f / 4))]
        if k in ("canShineCharge", "getBlueSpeed"):
            tiles = d.num(v.get("usedTiles", 0)) + (0.5 if v.get("openEnd", 0) else 0)
            if tiles + 0.01 < self.d.skill["shinecharge_tiles"]:
                raise Never()
            if k == "canShineCharge" and "canShinespark" not in d.enabled and "canShinechargeMovement" not in d.enabled:
                # Charging only helps if you can use it: shinespark/shinecharge
                # movement requirements follow separately and fail without those techs.
                pass
            return self.req(["SpeedBooster", "canDash"])
        if k == "shinespark":
            if "canShinespark" not in d.enabled:
                raise Never()
            e = d.num(v.get("frames", 0)) - d.num(v.get("excessFrames", 0))
            return dnf_and(self.tech("canShinespark", True), [clause(dmg=(e, e, e, e))])
        if k == "doorUnlockedAtNode":
            u = self.unlock_of(v)
            if not u:
                raise Never()
            return u
        if k in ("obstaclesCleared",):
            return [clause([f"obs:{o}" for o in v])]
        if k in ("obstaclesNotCleared",):
            return [clause([f"nobs:{o}" for o in v])]
        if k == "enemyKill":
            return self.enemy_kill(v)
        if k == "ridleyKill":
            return self.boss_kill("Ridley", v)
        # Things that need state we don't track, or tricks the presets don't include.
        if k in ("shineChargeFrames", "useFlashSuit", "gainFlashSuit", "gainBlueSuit", "haveBlueSuit",
                 "blueSuitShinecharge", "itemNotCollectedAtNode", "itemCollectedAtNode", "resetRoom",
                 "autoReserveTrigger", "resourceMissingAtMost", "resourceMaxCapacity", "speedBall"):
            raise Never()
        raise ValueError(f"unhandled requirement {k} in {self.room['name']}")

    def tech(self, name, with_other):
        d = self.d
        if name not in d.enabled:
            raise Never()
        key = (name, with_other)
        if key not in d.tech_cache:
            t = d.techs[name]
            try:
                r = self.req(list(t.get("techRequires", [])) + (list(t.get("otherRequires", [])) if with_other else []))
            except Never:
                r = []
            d.tech_cache[key] = r
        if not d.tech_cache[key]:
            raise Never()
        return d.tech_cache[key]

    def ammo(self, kind, count):
        a = [0, 0, 0]
        a[AMMO.index(kind)] = count
        return clause([ITEMS[kind]], ammo=a)

    def capacity(self, kind, count):
        cap = [0, 0, 0, 0, 0]
        atoms = []
        if kind in AMMO:
            cap[AMMO.index(kind)] = math.ceil(count / 5)
            atoms = [ITEMS[kind]]
        elif kind == "RegularEnergy":
            cap[3] = max(0, math.ceil((count - 99) / 100))
        elif kind == "ReserveEnergy":
            cap[4] = math.ceil(count / 100)
        elif kind == "Energy":
            e = max(0, count - 99)
            return clause(dmg=(e, e, e, e))
        return clause(atoms, cap=cap)

    def weapon_options(self, v):
        d = self.d
        names = v.get("explicitWeapons") or [w for w, x in d.weapons.items() if not x.get("situational")]
        names = [n for n in names if n not in v.get("excludedWeapons", [])]
        return [d.weapons[n] for n in names if n in d.weapons]

    def enemy_kill(self, v):
        d = self.d
        farm = set(v.get("farmableAmmo", []))
        out = TRUE
        bosses = []
        for group in v["enemies"]:
            opts = []
            for w in self.weapon_options(v):
                shots = []
                ok = True
                for en_name in group:
                    en = d.enemies.get(en_name)
                    if en is None:
                        raise ValueError(f"unknown enemy {en_name}")
                    if en_name in BOSS_ENERGY:
                        bosses.append(en_name)
                    inv = set(en.get("invul", []))
                    if w["name"] in inv or any(c in inv for c in w.get("categories", [])):
                        ok = False
                        break
                    mult = 1.0
                    for m in en.get("damageMultipliers", []):
                        if m["weapon"] == w["name"] or m["weapon"] in w.get("categories", []):
                            mult = m["value"]
                    dmg = w["damage"] * mult
                    if dmg <= 0:
                        ok = False
                        break
                    shots.append(math.ceil(en["hp"] / dmg))
                if not ok:
                    continue
                n = max(shots) if w.get("hitsGroup") else sum(shots)
                try:
                    use = self.req(w["useRequires"])
                except Never:
                    continue
                ammo_kind = next((s["ammo"]["type"] for s in (w.get("shotRequires") or []) if "ammo" in s), None)
                if ammo_kind:
                    lenient = d.skill["boss_ammo_leniency"] if any(e in BOSS_ENERGY for e in group) else d.skill["ammo_leniency"]
                    count = 1 if ammo_kind in farm else math.ceil(n * lenient)
                    use = dnf_and(use, [self.ammo(ammo_kind, count)])
                opts = dnf_or(opts, use)
            if not opts:
                raise Never()
            out = dnf_and(out, opts)
        for b in dict.fromkeys(bosses):
            e = d.skill["boss_energy"].get(b, 0)
            out = dnf_and(out, [clause(dmg=(e, e, e, e))])
        return out

    def boss_kill(self, name, v):
        return self.enemy_kill({"enemies": [[name]], "excludedWeapons": [] if v.get("powerBombs", True) else ["PowerBomb"]})


BOSS_ENERGY = {"Phantoon", "Draygon", "Ridley", "Mother Brain 2", "Botwoon 1", "Botwoon 2", "Kraid", "Crocomire",
               "Spore Spawn", "Golden Torizo", "Bomb Torizo", "Mother Brain 1"}


# ---------------------------------------------------------------- clause -> rule
def has(item, n=1):
    return {"rule": "Has", "item_name": item, "count": n}


def r_and(xs):
    xs = [x for x in xs if x["rule"] != "True_"]
    if any(x["rule"] == "False_" for x in xs):
        return {"rule": "False_"}
    if not xs:
        return {"rule": "True_"}
    if len(xs) == 1:
        return xs[0]
    return {"rule": "And", "children": xs}


def r_or(xs):
    xs = [x for x in xs if x["rule"] != "False_"]
    if any(x["rule"] == "True_" for x in xs):
        return {"rule": "True_"}
    if not xs:
        return {"rule": "False_"}
    uniq = []
    for x in xs:
        if x not in uniq:
            uniq.append(x)
    if len(uniq) == 1:
        return uniq[0]
    return {"rule": "Or", "children": uniq}


def clause_rule(c, skill, state):
    atoms, ammo, dmg, heat, heat_gl, cap = c
    parts = []
    for a in sorted(atoms):
        if a.startswith("obs:"):
            if a[4:] not in state:
                return None
            continue
        if a.startswith("nobs:"):
            if a[5:] in state:
                return None
            continue
        parts.append(has(a))
    for i, kind in enumerate(AMMO):
        packs = max(math.ceil(ammo[i] / 5), cap[i])
        if packs > skill["max_packs"][kind]:
            return None  # more ammo than the preset expects anyone to use
        if packs > 0:
            parts.append(has(ITEMS[kind], packs))
    if cap[3] > skill["max_tanks"]:
        return None
    if cap[3]:
        parts.append(has("Energy Tank", cap[3]))
    if cap[4]:
        parts.append(has("Reserve Tank", cap[4]))
    mult = skill["damage_leniency"]
    heat_run = "canHeatRun" in skill["techs"]
    opts = []
    for suits, d, hdmg in (((), dmg[0], heat + heat_gl), (("Varia Suit",), dmg[1], 0),
                           (("Gravity Suit",), dmg[2], heat_gl), (("Varia Suit", "Gravity Suit"), dmg[3], 0)):
        if hdmg and not heat_run:
            continue
        need = (d + hdmg / 4) * mult
        tanks = 0 if need <= 0 else max(0, math.floor((need - 99) / 100) + 1)
        if tanks > skill["max_tanks"]:
            continue
        energy = {"rule": "True_"} if tanks == 0 else {"rule": "HasFromList", "item_names": ["Energy Tank", "Reserve Tank"], "count": tanks}
        opts.append(r_and([has(s) for s in suits] + [energy]))
    if not opts:
        return None
    parts.append(r_or(opts))
    return r_and(parts)


def dnf_rule(dnf, skill, state=frozenset()):
    return r_or([r for r in (clause_rule(c, skill, state) for c in dnf) if r is not None])


def obs_ok(dnf, state):
    for c in dnf:
        if all((a[4:] in state) if a.startswith("obs:") else (a[5:] not in state) if a.startswith("nobs:") else True for a in c[0]):
            return True
    return False


# ---------------------------------------------------------------- rooms
SKIP_STRAT_KEYS = ("startsWithShineCharge", "endsWithShineCharge", "gModeRegainMobility", "wallJumpAvoid")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data")
    ap.add_argument("preset")
    args = ap.parse_args()
    root, preset = Path(args.data), Path(args.preset)
    skill = json.loads((preset / "skill.json").read_text())
    patch = json.loads((preset / "patch.json").read_text())
    data = Data(root, skill)

    addr_to_loc = {}
    for name, l in patch["locations"].items():
        for a in l["plm"]:
            addr_to_loc[a] = name

    rooms = []
    for f in sorted(glob.glob(str(root / "region" / "**" / "*.json"), recursive=True)):
        r = json.loads(Path(f).read_text())
        if "nodes" in r and r["area"] != "Ceres Station":
            rooms.append(r)
    by_id = {r["id"]: r for r in rooms}

    regions = {}  # name -> {"name", "exits": {to: [rules]}, "locations": []}
    locations = []
    events = {}  # (region, flag) -> [rules]
    skipped = {"strats": 0}

    def region(name):
        if name not in regions:
            regions[name] = {"name": name, "exits": {}, "locations": []}
        return regions[name]

    def add_exit(frm, to, rule):
        if rule["rule"] == "False_":
            return
        region(frm)["exits"].setdefault(to, []).append(rule)
        region(to)

    node_name = {}
    door_info = {}  # (room id, node id) -> dict

    def rname(room, node, state=frozenset(), tag=""):
        base = f"{room['name']}: {node_name[(room['id'], node)]}"
        if state:
            base += f" [{''.join(sorted(state))}]"
        return base + (f" ({tag})" if tag else "")

    for room in rooms:
        rid = room["id"]
        nodes = {n["id"]: n for n in room["nodes"]}
        for n in room["nodes"]:
            node_name[(rid, n["id"])] = n["name"]
        heated = any(e.get("heated") for e in room.get("roomEnvironments", []))

        # Door unlock requirements.
        unlock = {}

        def lock_dnf(n, ctx):
            if n["nodeType"] not in ("door",):
                return TRUE
            dnf = TRUE
            locks = [l for l in n.get("locks", []) if "f_ZebesSetAblaze" not in l.get("lock", [])]
            for l in locks:
                alts = []
                for s in l.get("unlockStrats", []):
                    alts = dnf_or(alts, ctx.safe(s["requires"]))
                dnf = dnf_and(dnf, alts)
            colored = any(l["lockType"] == "coloredDoor" for l in n.get("locks", []))
            sub = n.get("nodeSubType")
            if not colored and sub in ("red", "green", "yellow", "eye") and n.get("useImplicitDoorUnlocks", True) is not False:
                h = {"red": "h_openRedDoor", "green": "h_openGreenDoor", "yellow": "h_openYellowDoor", "eye": "h_openEyeDoor"}[sub]
                dnf = dnf_and(dnf, ctx.safe([h]))
            return dnf

        ctx = Ctx(data, room, lambda nid: unlock.get(nid, TRUE))
        for n in room["nodes"]:
            unlock[n["id"]] = lock_dnf(n, ctx)

        # Strat edges: (from, to, dnf, clears, resets, flags, kind) kind: in/out/normal
        edges = []
        for s in room["strats"]:
            if any(s.get(k) for k in SKIP_STRAT_KEYS) or s.get("bypassesDoorShell"):
                skipped["strats"] += 1
                continue
            ent, exc = s.get("entranceCondition"), s.get("exitCondition")
            if ent and [k for k in ent if k.startswith("comeIn")] != ["comeInNormally"]:
                skipped["strats"] += 1
                continue
            if exc and [k for k in exc if k.startswith("leave")] != ["leaveNormally"]:
                skipped["strats"] += 1
                continue
            try:
                dnf = ctx.req(s["requires"])
            except Never:
                skipped["strats"] += 1
                continue
            kind = "in" if ent else "out" if exc else "normal"
            edges.append((s["link"][0], s["link"][1], dnf, set(s.get("clearsObstacles", [])),
                          set(s.get("resetsObstacles", [])), s.get("setsFlags", []), kind))

        # Reachable obstacle states per node (structurally).
        starts = [nid for nid, n in nodes.items() if n["nodeType"] in ("door", "entrance")]
        if room["name"] == "Landing Site":
            starts.append(5)  # the ship (game start / save)
        states = {nid: set() for nid in nodes}
        todo = [(nid, frozenset()) for nid in starts]
        for t in todo:
            states[t[0]].add(t[1])
        while todo:
            nid, st = todo.pop()
            for (a, b, dnf, clears, resets, flags, kind) in edges:
                if a != nid or kind != "normal" or not obs_ok(dnf, st):
                    continue
                st2 = frozenset((st | clears) - resets)
                if st2 not in states[b]:
                    states[b].add(st2)
                    todo.append((b, st2))
        for (a, b, dnf, clears, resets, flags, kind) in edges:
            if kind == "in":
                st2 = frozenset(clears)
                if st2 not in states[b]:
                    states[b].add(st2)
                    # follow from the new state too
                    todo = [(b, st2)]
                    while todo:
                        nid, st = todo.pop()
                        for (a2, b2, dnf2, c2, r2, f2, k2) in edges:
                            if a2 != nid or k2 != "normal" or not obs_ok(dnf2, st):
                                continue
                            s3 = frozenset((st | c2) - r2)
                            if s3 not in states[b2]:
                                states[b2].add(s3)
                                todo.append((b2, s3))

        for nid, sts in states.items():
            for st in sts:
                region(rname(room, nid, st))

        # Normal strats.
        for (a, b, dnf, clears, resets, flags, kind) in edges:
            if kind != "normal":
                continue
            for st in states[a]:
                if not obs_ok(dnf, st):
                    continue
                rule = dnf_rule(dnf, skill, st)
                if rule["rule"] == "False_":
                    continue
                st2 = frozenset((st | clears) - resets)
                if a != b or st2 != st:
                    add_exit(rname(room, a, st), rname(room, b, st2), rule)
                for fl in flags:
                    if fl in ("f_ZebesSetAblaze", "f_BeatSuperMetroid", "f_AnimalsSaved"):
                        if "f_DefeatedMotherBrain" not in flags:
                            continue
                        fl = "f_DefeatedMotherBrain"
                    events.setdefault((rname(room, a, st), fl), []).append(rule)

        # Door nodes: (enter) and (exit) regions.
        for nid, n in nodes.items():
            if n["nodeType"] not in ("door", "entrance", "exit"):
                continue
            ent_r, exit_r = rname(room, nid, tag="enter"), rname(room, nid, tag="exit")
            if n["nodeType"] in ("door", "entrance"):
                region(ent_r)
                if n.get("useImplicitComeInNormally", True):
                    add_exit(ent_r, rname(room, nid), {"rule": "True_"})
            if n["nodeType"] in ("door", "exit"):
                region(exit_r)
                u = unlock[nid]
                if n.get("useImplicitLeaveNormally", True):
                    for st in states[nid]:
                        add_exit(rname(room, nid, st), exit_r, dnf_rule(u, skill, st))
            door_info[(rid, nid)] = {"room": room, "node": n, "enter": ent_r, "exit": exit_r}
        for (a, b, dnf, clears, resets, flags, kind) in edges:
            if kind == "in":
                rule = dnf_rule(dnf, skill)
                add_exit(rname(room, a, tag="enter"), rname(room, b, frozenset(clears)), rule)
            elif kind == "out":
                for st in states[a]:
                    if obs_ok(dnf, st):
                        add_exit(rname(room, a, st), rname(room, b, tag="exit"), dnf_rule(dnf_and(dnf, unlock[b]), skill, st))

        # Items, and flags yielded by nodes / locks.
        for nid, n in nodes.items():
            if n["nodeType"] == "item":
                loc = addr_to_loc[int(n["nodeAddress"], 16)]
                if loc in skill.get("out_of_logic", []):
                    continue
                item_r = f"{rname(room, nid)} (item)"
                region(item_r)
                lock = TRUE
                for l in n.get("locks", []):
                    alts = []
                    for s in l.get("unlockStrats", []):
                        alts = dnf_or(alts, ctx.safe(s["requires"]))
                    lock = dnf_and(lock, alts)
                for st in states[nid]:
                    add_exit(rname(room, nid, st), item_r, dnf_rule(lock, skill, st))
                # Standing at the item is standing at the node (round trips).
                region(item_r)["stay"] = True
                region(item_r)["locations"].append(loc)
            for fl in n.get("yields", []):
                if fl in data.flags and fl not in ("f_BeatSuperMetroid", "f_ZebesSetAblaze", "f_AnimalsSaved"):
                    for st in states[nid]:
                        events.setdefault((rname(room, nid, st), fl), []).append({"rule": "True_"})
            for l in n.get("locks", []):
                for fl in l.get("yields", []):
                    alts = []
                    for s in l.get("unlockStrats", []):
                        alts = dnf_or(alts, ctx.safe(s["requires"]))
                    cond = ctx.safe(l.get("lock", []))
                    for st in states[nid]:
                        events.setdefault((rname(room, nid, st), fl), []).append(dnf_rule(dnf_and(cond, alts), skill, st))

    # ---- connections ----
    doors = []
    conns = []
    for f in sorted(glob.glob(str(root / "connection" / "**" / "*.json"), recursive=True)):
        conns += json.loads(Path(f).read_text()).get("connections", [])
    kinds = {"HorizontalDoor": "sm_horizontal", "VerticalDoor": "sm_vertical", "Elevator": "sm_elevator"}
    for c in conns:
        a, b = c["nodes"]
        ka, kb = (a["roomid"], a["nodeid"]), (b["roomid"], b["nodeid"])
        if ka not in door_info or kb not in door_info:
            continue  # Ceres
        da, db = door_info[ka], door_info[kb]
        fwd = c["direction"] == "Forward"
        add_exit(da["exit"], db["enter"], {"rule": "True_"})
        name_a = f"{da['room']['name']}: {da['node']['name']}"
        name_b = f"{db['room']['name']}: {db['node']['name']}"
        if not fwd:
            add_exit(db["exit"], da["enter"], {"rule": "True_"})
        kind = kinds.get(c["connectionType"])
        tourian = "Tourian" in (da["room"]["area"], db["room"]["area"])
        if kind is None or fwd or tourian:
            continue
        # "outside" = the node on the left/top of the connection (it exits right/down).
        first, second = (da, db) if a["position"] in ("left", "top") else (db, da)
        nf = f"{first['room']['name']}: {first['node']['name']}"
        ns = f"{second['room']['name']}: {second['node']['name']}"
        doors.append({
            "name": f"{nf} / {ns}",
            "type": kind,
            "outside": {"exit": second["enter"], "region": first["exit"], "to": second["enter"]},
            "inside": {"exit": first["enter"], "region": second["exit"], "to": first["enter"]},
            "outside_place": first["room"]["name"],
            "inside_place": second["room"]["name"],
            "sm": {
                "outside_node": [first["room"]["id"], first["node"]["id"]],
                "inside_node": [second["room"]["id"], second["node"]["id"]],
                "outside_door": first["node"].get("nodeAddress"),
                "inside_door": second["node"].get("nodeAddress"),
                # Which way Samus travels through each side's door header.
                "outside_dir": first["node"].get("doorOrientation") if kind != "sm_elevator" else None,
                "inside_dir": second["node"].get("doorOrientation") if kind != "sm_elevator" else None,
            },
        })

    # ---- events ----
    for (rn, fl), rules in events.items():
        rule = r_or(rules)
        if rule["rule"] == "False_":
            continue
        ev_r = f"{rn} ({fl})"
        add_exit(rn, ev_r, rule)
        region(ev_r)["stay"] = True
        if fl == "f_DefeatedMotherBrain":
            # The goal: the escape (vanilla doors, not in logic) takes you back to the
            # ship, so the round trip holds.
            add_exit(ev_r, "Landing Site: Ship", {"rule": "True_"})
        region(ev_r)["locations"].append(("event", fl))

    # ---- output ----
    import_ap = json.loads((preset / "ap_items.json").read_text())
    out_regions = []
    out_locs = []
    loc_seen = set()
    for r in regions.values():
        exits = [{"name": to, "to": to, "rule": r_or(rules)} for to, rules in r["exits"].items()]
        out_regions.append({"name": r["name"], "exits": exits, **({"stay": True} if r.get("stay") else {})})
        for l in r["locations"]:
            if isinstance(l, tuple):
                name = f"{l[1]} @ {r['name']}"
                out_locs.append({"name": name, "id": None, "region": r["name"], "rule": {"rule": "True_"}, "event_item": l[1]})
            else:
                loc_seen.add(l)
                out_locs.append({"name": l, "id": import_ap["location_ids"][l], "region": r["name"], "rule": {"rule": "True_"}})
    missing = [l for l in import_ap["location_ids"] if l not in loc_seen and l in patch["locations"]
               and not patch["locations"][l]["boss"] and l not in skill.get("out_of_logic", [])]
    if missing:
        sys.exit(f"locations without an item node: {missing}")
    # Locations the preset leaves out of logic keep their vanilla item (the ROM builder
    # puts it there), so that item leaves the pool.
    pool = [dict(p) for p in import_ap["pool"]]
    for l in skill.get("out_of_logic", []):
        v = patch["locations"][l]["vanilla_item"]
        p = next(p for p in pool if p["name"] == v and p["count"] > 0)
        p["count"] -= 1
    pool = [p for p in pool if p["count"] > 0]

    # Like AP's own SM world, only the copies the logic can ever count are
    # progression (the most packs/tanks any rule asks for); the rest are filler.
    # That leaves the fill room to work with (everything progression makes it fail
    # a lot with Super Metroid's tight start).
    need = {}
    tanks = 0

    def walk(r):
        nonlocal tanks
        k = r["rule"]
        if k == "Has":
            need[r["item_name"]] = max(need.get(r["item_name"], 0), r.get("count", 1))
        elif k == "HasFromList":
            tanks = max(tanks, r["count"])
        for c in r.get("children", []):
            walk(c)

    for r in regions.values():
        for rules in r["exits"].values():
            for rule in rules:
                walk(rule)
    split = []
    for p in pool:
        n = p["count"]
        if p["name"] in ("Missile", "Super Missile", "Power Bomb", "Energy Tank", "Reserve Tank"):
            want = need.get(p["name"], 0)
            if p["name"] == "Energy Tank":
                want = max(want, min(n, tanks))
            elif p["name"] == "Reserve Tank":
                want = max(want, max(0, tanks - next(q["count"] for q in pool if q["name"] == "Energy Tank")))
            want = min(want, n)
            if want:
                split.append({"name": p["name"], "classification": "progression", "count": want})
            if n - want:
                split.append({"name": p["name"], "classification": "filler", "count": n - want})
        else:
            split.append(p)
    pool = split
    start = "Landing Site: Ship"
    logic = {
        "format": 2,
        "game": "Super Metroid",
        "world_version": "sm-json-data " + skill.get("data_version", ""),
        # Only count a place as reached if you can get back from it (see DESIGN.md):
        # the generator's round-trip sweep.
        "options": {"skill": skill["name"], "round_trip": True,
                    # Placed last by the fill, so they end up early: the start (Blue
                    # Brinstar) has no way back up without Morph and Missiles.
                    "early_items": ["Morph Ball", "Missile"]},
        "start_region": start,
        "completion": {"rule": "Has", "item_name": "f_DefeatedMotherBrain", "count": 1},
        "precollected": [],
        "regions": out_regions,
        "locations": out_locs,
        "items": import_ap["items"],
        "pool": pool,
    }
    (preset / "logic.json").write_text(json.dumps(logic, separators=(",", ":")))
    # Run map rooms: each item location's room, and each room by the pointer the game
    # keeps in $079B (the room header in bank $8F).
    loc_room = {}
    room_ptrs = {}
    for room in rooms:
        a = int(room["roomAddress"], 16)
        room_ptrs[f"{(a & 0x7FFF) | 0x8000}"] = room["name"]
        for n in room["nodes"]:
            if n["nodeType"] == "item":
                loc = addr_to_loc[int(n["nodeAddress"], 16)]
                if loc not in skill.get("out_of_logic", []):
                    loc_room[loc] = room["name"]
    places = {"locations": loc_room, "rooms": room_ptrs}
    (preset / "doors.json").write_text(json.dumps({"format": 1, "game": "Super Metroid", "doors": doors, "places": places}, indent=1))
    n_exits = sum(len(r["exits"]) for r in out_regions)
    print(f"logic.json: {len(out_regions)} regions, {n_exits} exits, {len(out_locs)} locations "
          f"({len(events)} event spots); {skipped['strats']} strats left out; doors.json: {len(doors)} doors")


if __name__ == "__main__":
    main()
