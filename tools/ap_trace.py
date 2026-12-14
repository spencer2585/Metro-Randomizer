"""
Turn Python access rules (lambdas) into data by exploring every branch.

A rule like `lambda state: state.has('Hookshot', p) or can_lift_rocks(state, p)`
only ever asks the state questions. We run it against a fake state that answers
each question both ways (re-running the rule once per combination) and record
which combinations make it True. Because AP logic is monotone (having more
never makes something unreachable), each True path becomes a clause
"has these items at these counts and can reach these regions", and the rule is
the OR of those clauses. tools/validate_export.py then checks the result
against AP itself.

Questions handled: has / has_any / has_all / count / has_group / count_group /
_lttp_has_key-style direct prog_items lookups / region, location and entrance
reachability. Unknown attributes fall through to CollectionState's own methods
(bound to the fake state), which then end up asking these same questions.
"""

import types
from collections import defaultdict


class TooManyPaths(Exception):
    pass


class _Oracle:
    """Replays a prefix of decisions, then always takes option 0 and records the rest."""

    def __init__(self, script):
        self.script = script
        self.taken = []  # (choice index, number of options)

    def choose(self, n_options: int) -> int:
        i = len(self.taken)
        c = self.script[i] if i < len(self.script) else 0
        self.taken.append((c, n_options))
        return c


class _Counts:
    """state.prog_items[player]: indexing asks for an item count."""

    def __init__(self, fake):
        self.fake = fake

    def __getitem__(self, item):
        return self.fake._count(item)

    def get(self, item, default=0):
        return self.fake._count(item)


class _Regions:
    """state.reachable_regions[player]: `region in ...` asks a reachability question."""

    def __init__(self, fake):
        self.fake = fake

    def __contains__(self, region):
        return self.fake._region(region.name)


class _AlwaysFresh(dict):
    def __getitem__(self, key):
        return False


class _NoPath(dict):
    def __setitem__(self, key, value):
        pass


class FakeState:
    def __init__(self, multiworld, player, oracle, maxima, collection_state_cls):
        object.__setattr__(self, "_init", True)
        self.multiworld = multiworld
        self.player = player
        self._oracle = oracle
        self._maxima = maxima          # item -> max obtainable count
        self._bounds = {}              # item -> [lo, hi] decided on this path
        self._regions = {}             # region -> bool decided on this path
        self._cs = collection_state_cls
        self.prog_items = defaultdict(lambda: _Counts(self))
        self.reachable_regions = defaultdict(lambda: _Regions(self))
        self.stale = _AlwaysFresh()
        self.path = _NoPath()

    # ---- primitive questions ----
    def _bound(self, item):
        if item not in self._bounds:
            self._bounds[item] = [0, self._maxima.get(item, 0)]
        return self._bounds[item]

    def _at_least(self, item, n):
        b = self._bound(item)
        if b[0] >= n:
            return True
        if b[1] < n:
            return False
        if self._oracle.choose(2) == 0:
            b[0] = n
            return True
        b[1] = n - 1
        return False

    def _count(self, item):
        b = self._bound(item)
        if b[0] == b[1]:
            return b[0]
        options = list(range(b[0], b[1] + 1))
        v = options[self._oracle.choose(len(options))]
        b[0] = b[1] = v
        return v

    def _region(self, name):
        if name not in self._regions:
            self._regions[name] = self._oracle.choose(2) == 0
        return self._regions[name]

    # ---- CollectionState API ----
    def has(self, item, player, count=1):
        return self._at_least(item, count)

    def has_any(self, items, player):
        return any(self._at_least(i, 1) for i in items)

    def has_all(self, items, player):
        return all(self._at_least(i, 1) for i in items)

    def has_all_counts(self, counts, player):
        return all(self._at_least(i, c) for i, c in counts.items())

    def has_any_count(self, counts, player):
        return any(self._at_least(i, c) for i, c in counts.items())

    def count(self, item, player):
        return self._count(item)

    def has_from_list(self, items, player, count):
        return sum(self._count(i) for i in items) >= count

    def has_from_list_unique(self, items, player, count):
        return sum(1 for i in items if self._at_least(i, 1)) >= count

    def _group(self, group):
        return self.multiworld.worlds[self.player].item_name_groups[group]

    def has_group(self, group, player, count=1):
        return sum(self._count(i) for i in sorted(self._group(group))) >= count

    def has_group_unique(self, group, player, count=1):
        return sum(1 for i in sorted(self._group(group)) if self._at_least(i, 1)) >= count

    def count_group(self, group, player):
        return sum(self._count(i) for i in sorted(self._group(group)))

    def count_group_unique(self, group, player):
        return sum(1 for i in sorted(self._group(group)) if self._at_least(i, 1))

    def can_reach(self, spot, resolution_hint=None, player=None):
        if isinstance(spot, str):
            if resolution_hint == "Location":
                return self.multiworld.get_location(spot, player).can_reach(self)
            if resolution_hint == "Entrance":
                return self.multiworld.get_entrance(spot, player).can_reach(self)
            return self._region(spot)
        return spot.can_reach(self)

    def can_reach_region(self, spot, player):
        return self._region(spot)

    def can_reach_location(self, spot, player):
        return self.multiworld.get_location(spot, player).can_reach(self)

    def can_reach_entrance(self, spot, player):
        return self.multiworld.get_entrance(spot, player).can_reach(self)

    def update_reachable_regions(self, player):
        pass

    def __getattr__(self, name):
        # Mixin methods (e.g. ALttP's _lttp_has_key) live on CollectionState; run them on us.
        attr = getattr(self._cs, name, None)
        if callable(attr):
            return types.MethodType(attr, self)
        raise AttributeError(f"fake state has no {name!r} (rule touches unsupported state)")


def trace_rule(rule, multiworld, player, maxima, collection_state_cls, max_paths=200_000):
    """Return the rule as JSON (rule_builder-style primitives), or raise."""
    clauses = []
    script = []
    paths = 0
    while True:
        oracle = _Oracle(script)
        fake = FakeState(multiworld, player, oracle, maxima, collection_state_cls)
        result = bool(rule(fake))
        paths += 1
        if paths > max_paths:
            raise TooManyPaths(paths)
        if result:
            clause = (
                tuple(sorted((i, b[0]) for i, b in fake._bounds.items() if b[0] > 0)),
                tuple(sorted(r for r, ok in fake._regions.items() if ok)),
            )
            clauses.append(clause)
        # Backtrack: bump the last decision that still has untried options.
        taken = oracle.taken
        while taken and taken[-1][0] + 1 >= taken[-1][1]:
            taken.pop()
        if not taken:
            break
        script = [c for c, _ in taken[:-1]] + [taken[-1][0] + 1]

    return _to_json(_minimize(clauses))


def _implies(a, b):
    """Clause a's requirements are a subset of b's (so b is redundant)."""
    items_a, regions_a = a
    items_b, regions_b = b
    need_b = dict(items_b)
    return all(need_b.get(i, 0) >= n for i, n in items_a) and set(regions_a) <= set(regions_b)


def _minimize(clauses):
    uniq = list(dict.fromkeys(clauses))
    uniq.sort(key=lambda c: (len(c[0]) + len(c[1]), c))
    kept = []
    for c in uniq:
        if not any(_implies(k, c) for k in kept):
            kept.append(c)
    return kept


def _to_json(clauses):
    if not clauses:
        return {"rule": "False_"}

    def clause_json(c):
        parts = [{"rule": "Has", "item_name": i, "count": n} for i, n in c[0]]
        parts += [{"rule": "CanReachRegion", "region_name": r} for r in c[1]]
        if not parts:
            return {"rule": "True_"}
        return parts[0] if len(parts) == 1 else {"rule": "And", "children": parts}

    if any(not c[0] and not c[1] for c in clauses):
        return {"rule": "True_"}
    js = [clause_json(c) for c in clauses]
    return js[0] if len(js) == 1 else {"rule": "Or", "children": js}
