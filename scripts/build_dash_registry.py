#!/usr/bin/env python3
"""Build dashboards/registry.json: the list the Desktop + tab's Browse shows.

    python3 scripts/build_dash_registry.py           # rewrite dashboards/registry.json
    python3 scripts/build_dash_registry.py --check   # exit 1 if it is out of date or a dashboard is wrong

Each folder dashboards/<id>/ is one ready-made dashboard (apps/desktop/DASHBOARDS.md section 1c).
The registry lists its manifest fields and every file with its size and SHA-256; the app downloads
exactly those files and refuses any that differ. It is generated, never edited by hand.

Checks, beyond the schema (schemas/govbot.dashboards.registry.schema.json):
  * the folder name is the manifest id, the name is at most 40 characters and is not a built-in tab;
  * every catalog it names is in catalogs/data.json;
  * govbot.js and govbot.css are byte for byte the SDK's (apps/desktop/dashboards/sdk/);
  * the entry page exists; only plain files of the allowed kinds, no dot-names, no links;
  * at most 200 files, 2 MiB a file and 10 MiB a dashboard (the app's download limits).
`govbot dash check` on each folder runs in actions/govbot/tests/dash_check.rs.
"""
import argparse
import hashlib
import json
import re
import sys
from pathlib import Path

from jsonschema import Draft7Validator

ROOT = Path(__file__).resolve().parent.parent
DASHBOARDS = ROOT / "dashboards"
REGISTRY = DASHBOARDS / "registry.json"
SCHEMA = ROOT / "schemas" / "govbot.dashboards.registry.schema.json"
CATALOGS = ROOT / "catalogs" / "data.json"
SDK = ROOT / "apps" / "desktop" / "dashboards" / "sdk"

ID_RE = re.compile(r"^[a-z0-9][a-z0-9-]{0,62}$")
RESERVED = {"for-you", "explore"}
# Control and format characters the app removes from a name before it counts it (dash_frame::clean_text).
INVISIBLE = re.compile("[\x00-\x1f\x7f-\x9f\u00ad\u0600-\u0605\u061c\u06dd\u070f\u180e\u200b-\u200f\u202a-\u202e\u2060-\u206f\ufeff\ufff9-\ufffb\U000110bd\U0001d173-\U0001d17a\U000e0001\U000e0020-\U000e007f]")
MAX_NAME = 40
# The one fold table every reader of the tab-name rule uses (made by scripts/gen_name_fold.py).
_FOLD = json.loads((ROOT / "apps" / "desktop" / "dashboards" / "name-fold.json").read_text(encoding="utf-8"))
TWINS = {p[0]: p[1:] for p in _FOLD["twins"].split(" ")}
IGNORE = [tuple(r) for r in _FOLD["ignore"]]
BUILT_IN_NAMES = ["For You", "Explore", "Settings", "Add"]


def name_key(name):
    """What a name looks like at a glance: twins looked up (look-alike letters, i/I/l/1/| as one), an ASCII
    capital lower-cased, the ignored ranges (spaces, punctuation, marks, invisible characters) dropped.
    Only the table decides, never Python's idea of a letter, so it agrees with the app."""
    out = []
    for c in name:
        if c in TWINS:
            out.append(TWINS[c])
            continue
        c = c.lower() if "A" <= c <= "Z" else c
        if not any(lo <= ord(c) <= hi for lo, hi in IGNORE):
            out.append(c)
    return "".join(out)


def is_built_in_name(name):
    k = name_key(name)
    return any(name_key(b) == k for b in BUILT_IN_NAMES) or (k != "" and set(k) == {"+"})
ALLOWED_EXT = {".html", ".css", ".js", ".json", ".svg", ".png", ".jpg", ".jpeg", ".webp", ".gif", ".txt", ".md"}
MAX_FILES, MAX_FILE, MAX_TOTAL = 200, 2 * 1024 * 1024, 10 * 1024 * 1024
SDK_FILES = ["govbot.js", "govbot.css"]


# The name rule every file Govbot writes into a dashboard folder follows: `dashboards::path_problem` in
# apps/desktop/src-tauri/src/dashboards.rs (a test keeps these lists equal to that file's).
INSTRUCTION_NAMES = {"claude.md", "claude.local.md", "agents.md", "gemini.md", "request.md", "govbot_way.md", "dashboards.md"}
TOOL_FILES = {"package.json", "node_modules", "deno.json", "composer.json", "nodemon.json", "requirements.txt"}
TOOL_STARTS = ("gulpfile.", "gruntfile.", "jakefile.")
WINDOWS_RESERVED = {"con", "prn", "aux", "nul"}


def name_problem(rel):
    """Why this file name (forward slashes) can't ship in a registry dashboard, or None."""
    if not rel or len(rel) > 120:
        return "is empty or too long"
    for part in rel.split("/"):
        lower = part.lower()
        stem = lower.split(".")[0]
        config = any(lower.endswith(f"{sep}{w}.{e}") for sep in (".", "-") for w in ("config", "conf") for e in ("js", "mjs", "json"))
        if (not part or part.startswith(".") or part.endswith(".") or len(part) > 64
                or not all(c.isascii() and (c.isalnum() or c in "._-") for c in part)
                or stem in WINDOWS_RESERVED or (len(stem) == 4 and stem[:3] in ("com", "lpt") and stem[3].isdigit())
                or lower in INSTRUCTION_NAMES or lower in TOOL_FILES or lower.startswith(TOOL_STARTS) or config):
            return f"{part!r} is not a name a dashboard file can have (instruction files, build-tool files and Windows device names are refused)"
    return None


def files_of(folder):
    """Every plain file under folder as (relative posix path, Path), skipping dot-names."""
    out = []
    for p in sorted(folder.rglob("*")):
        rel = p.relative_to(folder)
        if any(part.startswith(".") for part in rel.parts):
            continue
        if p.is_dir() and not p.is_symlink():
            continue  # a folder holds files, which are listed; a linked folder falls through and is refused
        out.append((rel.as_posix(), p))
    return out


def entry_for(folder, known_catalogs):
    """(registry entry, problems) for one dashboard folder."""
    problems = []
    where = f"dashboards/{folder.name}"
    try:
        m = json.loads((folder / "dashboard.json").read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        return None, [f"{where}: dashboard.json is not readable JSON ({e})"]
    ident = m.get("id")
    if ident != folder.name:
        problems.append(f"{where}: manifest id {ident!r} must equal the folder name")
    if not isinstance(ident, str) or not ID_RE.match(ident) or ident in RESERVED:
        problems.append(f"{where}: id must match {ID_RE.pattern} and not be reserved")
    # The name as the app counts it: invisible characters removed, trimmed, characters (not UTF-16 units).
    name = m.get("name") if isinstance(m.get("name"), str) else ""
    shown = INVISIBLE.sub("", name).strip()
    if not shown or len(shown) > MAX_NAME or is_built_in_name(shown):
        problems.append(f"{where}: name must be 1 to 40 characters and not a built-in tab name")
    cats = []
    for c in m.get("catalogs") or []:
        if not isinstance(c, dict) or c.get("id") not in known_catalogs:
            problems.append(f"{where}: catalog {c.get('id') if isinstance(c, dict) else c!r} is not in catalogs/data.json")
            continue
        cats.append({"id": c["id"], "required": bool(c.get("required"))})
    listing, total = [], 0
    for rel, path in files_of(folder):
        if path.is_symlink() or not path.is_file():
            problems.append(f"{where}/{rel}: only plain files (no links or folders of links)")
            continue
        bad_name = name_problem(rel)
        if bad_name:
            problems.append(f"{where}/{rel}: {bad_name}")
            continue
        if path.suffix.lower() not in ALLOWED_EXT:
            problems.append(f"{where}/{rel}: a {path.suffix or 'no'} extension is not allowed in a dashboard")
            continue
        data = path.read_bytes()
        if len(data) > MAX_FILE:
            problems.append(f"{where}/{rel}: {len(data)} bytes is over the {MAX_FILE} limit")
        total += len(data)
        listing.append({"path": rel, "size": len(data), "sha256": hashlib.sha256(data).hexdigest()})
    if len(listing) > MAX_FILES:
        problems.append(f"{where}: {len(listing)} files is over the {MAX_FILES} limit")
    if total > MAX_TOTAL:
        problems.append(f"{where}: {total} bytes is over the {MAX_TOTAL} limit")
    entry_page = m.get("entry") or "index.html"
    if entry_page not in {f["path"] for f in listing}:
        problems.append(f"{where}: the entry page {entry_page!r} is not in the folder")
    for sdk in SDK_FILES:
        mine, theirs = folder / sdk, SDK / sdk
        if not mine.is_file() or mine.read_bytes() != theirs.read_bytes():
            problems.append(f"{where}/{sdk}: must be the SDK's copy unchanged (apps/desktop/dashboards/sdk/{sdk})")
    entry = {
        "id": ident,
        "name": name,
        "version": str(m.get("version", "")),
        "author": str(m.get("author", "")),
        "description": str(m.get("description", "")),
        "catalogs": cats,
        "listens": list(m.get("listens") or []),
        "size_bytes": total,
        "files": listing,
    }
    if m.get("icon"):
        entry["icon"] = str(m["icon"])
    return entry, problems


def build():
    """(registry dict, problems)."""
    known = {d["identifier"] for d in json.loads(CATALOGS.read_text())["dataset"]}
    out, problems = [], []
    folders = sorted(p for p in DASHBOARDS.iterdir() if p.is_dir() and not p.name.startswith(".")) if DASHBOARDS.is_dir() else []
    for f in folders:
        entry, p = entry_for(f, known)
        problems += p
        if entry:
            out.append(entry)
    reg = {"schema": 1, "dashboards": out}
    validator = Draft7Validator(json.loads(SCHEMA.read_text()))
    for e in sorted(validator.iter_errors(reg), key=lambda e: list(map(str, e.absolute_path))):
        path = "$" + "".join(f"[{p!r}]" if isinstance(p, str) else f"[{p}]" for p in e.absolute_path)
        problems.append(f"schema {path}: {e.message}")
    return reg, problems


def text(reg):
    return json.dumps(reg, indent=2, ensure_ascii=False) + "\n"


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--check", action="store_true", help="exit 1 if registry.json is out of date or a dashboard is wrong")
    args = ap.parse_args(argv)
    reg, problems = build()
    if problems:
        print("\n".join(problems), file=sys.stderr)
        return 1
    if args.check:
        have = REGISTRY.read_text(encoding="utf-8") if REGISTRY.is_file() else ""
        if have != text(reg):
            print("dashboards/registry.json is out of date: run python3 scripts/build_dash_registry.py", file=sys.stderr)
            return 1
        print(f"dashboards/registry.json is current ({len(reg['dashboards'])} dashboards)")
        return 0
    DASHBOARDS.mkdir(exist_ok=True)
    REGISTRY.write_text(text(reg), encoding="utf-8")
    print(f"wrote {REGISTRY.relative_to(ROOT)} ({len(reg['dashboards'])} dashboards)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
