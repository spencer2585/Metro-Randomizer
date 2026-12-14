"""Build a SoH preset's soh_base.json: the parts of a SoH 9.3.2 spoiler file that don't
depend on the seed.

    python tools/make_soh_preset.py <soh-spoiler.json> <preset-dir>

<soh-spoiler.json> is a spoiler SoH itself generated with its default settings (it gives
the full settings block and the set of locations SoH expects). <preset-dir> holds the
preset's logic.json and soh_overrides.json; the module dir above it holds soh_tables.json.

soh_overrides.json maps SoH setting names to the values that make SoH play like the
apworld options in options.json (see DESIGN.md, "SoH settings").

Output <preset-dir>/soh_base.json:
  settings   SoH's settings block with the overrides applied
  fixed      locations SoH expects that our logic doesn't place (unshuffled skulltula
             tokens, vanilla shops, ...) with their vanilla contents
"""
import json
import sys
from pathlib import Path


def main(spoiler_path, preset):
    preset = Path(preset)
    spoiler = json.loads(Path(spoiler_path).read_text(encoding="utf-8"))
    tables = json.loads((preset.parent / "soh_tables.json").read_text(encoding="utf-8"))
    logic = json.loads((preset / "logic.json").read_text(encoding="utf-8"))
    overrides = json.loads((preset / "soh_overrides.json").read_text(encoding="utf-8"))

    if spoiler["version"] != tables["soh_version"]:
        sys.exit(f"spoiler is from {spoiler['version']}, tables are for {tables['soh_version']}")

    settings = dict(spoiler["settings"])
    for key, value in overrides.items():
        if key.startswith("//"):
            continue
        if key not in settings:
            sys.exit(f"SoH has no setting {key!r}")
        settings[key] = value

    ours = {l["name"] for l in logic["locations"] if l.get("id") is not None}
    missing = ours - set(tables["locations"])
    if missing:
        sys.exit(f"logic locations SoH doesn't know: {sorted(missing)}")
    fixed = {}
    for name, value in spoiler["locations"].items():
        if name in ours:
            continue
        item = value if isinstance(value, str) else value["item"]
        loc = tables["locations"][name]
        expect = loc.get("unshuffled", loc["vanilla"])
        if item != expect:
            sys.exit(f"{name}: SoH placed {item!r}, expected the vanilla {expect!r} (setting mismatch?)")
        fixed[name] = value

    out = {"format": 1, "settings": settings, "fixed": fixed}
    (preset / "soh_base.json").write_text(json.dumps(out, indent=1, ensure_ascii=False), encoding="utf-8")
    print(f"{len(settings)} settings ({len(overrides)} overridden), {len(fixed)} fixed locations")


if __name__ == "__main__":
    main(*sys.argv[1:3])
