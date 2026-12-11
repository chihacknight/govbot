#!/usr/bin/env python3
"""Build a legislator-name roster for the Pages dashboard.

Some jurisdictions (Alaska, Wyoming, ...) publish bill sponsors by *surname
only* — the bill metadata carries ``"name": "Hall"`` with no first name, so the
dashboard's detail card can only show "Hall". This script builds a compact
lookup that lets the dashboard fill in the full name ("Carolyn Hall") client
side.

Source of truth is the public-domain (CC0) Open States people repo
(https://github.com/openstates/people), a directory of one YAML file per
current legislator. We read ``data/<state>/legislature/*.yml`` and, per state,
map each legislator's family name to their given + full name.

Output shape (``docs/src/dashboard/people.json``)::

    {
      "ak": { "hall": [["Carolyn", "Carolyn Hall", "Democratic",
                        "House District 19"]], ... },
      "wy": { "campbell": [["Elissa", "Elissa Campbell", "Republican",
                            "House District 58"],
                           ["Kevin", "Kevin Campbell", "Republican",
                            "Senate District 27"]], ... }
    }

Each entry is ``[given, full, party, area]``. ``party`` and ``area`` are the
legislator's **current** party (the party role with no end date) and the seat
they represent (chamber + district, e.g. "Senate District 5"); either is an
empty string when Open States doesn't record it. The first two fields keep the
same positions they always had, so name resolution is unchanged — party/area
are additive.

Chambers are intentionally merged: OpenStates sometimes tags a sponsor's
chamber unreliably (a Wyoming *Senate* file can arrive tagged ``lower``), so
the dashboard resolves a surname against the whole state and only substitutes a
full name when the match is unambiguous. Keeping every same-surname legislator
in the list lets it make that call (and disambiguate "Campbell, K" by initial).

Contact details and anything that drifts week to week (committee assignments,
office, contacts) are still omitted — only the name, current party, and current
seat are emitted, so the file stays small and stable.

Usage:
    # Against a local checkout of openstates/people:
    python3 scripts/build_people_roster.py \
        --people-dir /tmp/openstates-people \
        --output docs/src/dashboard/people.json

The script exits non-zero without writing when it finds no legislators, so a
failed/empty clone in CI leaves the committed roster in place rather than
blanking it. Requires PyYAML (already used across the repo's tooling).
"""

import argparse
import datetime
import json
import re
import sys
from pathlib import Path

import yaml


# Open States role `type` -> the chamber word a reader recognizes. Types that
# aren't a legislative seat (e.g. "governor", "mayor") map to nothing, so a
# non-legislator role never produces a bogus "District" label.
_CHAMBER = {"upper": "Senate", "lower": "House", "legislature": ""}


def _current(items):
    """Pick the 'current' entry from an Open States list of role/party dicts.

    Open States keeps history: past roles/parties carry an ``end_date``, the
    active one does not. Prefer an entry with no ``end_date``; among several,
    the latest ``start_date`` wins; if every entry has ended, fall back to the
    most recently started so we still show something rather than nothing.
    """
    rows = [r for r in (items or []) if isinstance(r, dict)]
    if not rows:
        return None
    # Dates come back from YAML as date objects or ISO strings; coerce to a
    # string so comparisons never mix types (ISO strings sort chronologically).
    def _s(v):
        return str(v).strip() if v else ""
    active = [r for r in rows if not _s(r.get("end_date"))]
    pool = active or rows
    return max(pool, key=lambda r: _s(r.get("start_date")))


def _area(role):
    """Human seat label from a current legislative role, or "" — e.g.
    "Senate District 5", "House District 19", or "District 3" when the chamber
    is unknown. A named (non-numeric) district is shown as-is beside the chamber
    ("House · 3rd Middlesex") rather than forced into "District <text>"."""
    if not role:
        return ""
    chamber = _CHAMBER.get((role.get("type") or "").strip().lower())
    if chamber is None:  # a non-legislative role — no seat to describe
        return ""
    district = str(role.get("district") or "").strip()
    if not district:
        return chamber  # e.g. an at-large "legislature" seat carries no number
    if district.isdigit() or (len(district) <= 4 and district[:-1].isdigit()):
        return f"{chamber} District {district}".strip()
    return f"{chamber} · {district}".strip(" ·")


def _federal_area(role):
    """Seat label for a member of Congress: "U.S. House · NY-7", "U.S. House · ND
    at-large" (Open States' "ND-AL"), or "U.S. Senate · Indiana"."""
    if not role:
        return ""
    district = str(role.get("district") or "").strip()
    kind = (role.get("type") or "").strip().lower()
    if kind == "upper":
        return ("U.S. Senate · " + district) if district else "U.S. Senate"
    if kind == "lower":
        if district.upper().endswith("-AL"):
            district = district[:-3] + " at-large"
        return ("U.S. House · " + district) if district else "U.S. House"
    return ""


def load_person(path, federal=False):
    """Return (given, family, full, party, area) for one legislator YAML, or
    None to skip.

    Reads the name fields plus the *current* party and seat. A file missing a
    family or full name (mononyms, malformed records) is skipped rather than
    guessed at; missing party/area degrade to "".
    """
    try:
        doc = yaml.safe_load(path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001 - one bad file must not stop the build
        print(f"warning: could not parse {path}: {exc}", file=sys.stderr)
        return None
    if not isinstance(doc, dict):
        return None
    full = (doc.get("name") or "").strip()
    family = (doc.get("family_name") or "").strip()
    given = (doc.get("given_name") or "").strip()
    if not full or not family:
        return None
    party_row = _current(doc.get("party"))
    party = (party_row.get("name") or "").strip() if party_row else ""
    # Only legislative roles describe a seat; _area() ignores anything else.
    roles = [r for r in (doc.get("roles") or [])
             if isinstance(r, dict) and (r.get("type") or "").strip().lower() in _CHAMBER]
    area = (_federal_area if federal else _area)(_current(roles))
    return given, family, full, party, area


def build_roster(people_dir):
    """Walk data/<state>/legislature/*.yml into {state: {family_lower: [[given, full, party, area]]}}.

    Congress (data/us) is included under "usa" — data.json's federal state code —
    so federal bill sponsors get their party and seat ("U.S. House · NY-7") too."""
    data_dir = Path(people_dir) / "data"
    roster = {}
    count = 0
    for state_dir in sorted(p for p in data_dir.glob("*") if p.is_dir()):
        federal = state_dir.name == "us"
        state = "usa" if federal else state_dir.name
        leg_dir = state_dir / "legislature"
        if not leg_dir.is_dir():
            continue
        by_family = {}
        for yml in sorted(leg_dir.glob("*.yml")):
            person = load_person(yml, federal=federal)
            if not person:
                continue
            given, family, full, party, area = person
            entries = by_family.setdefault(family.lower(), [])
            entry = [given, full, party, area]
            # Guard against the same legislator appearing twice (compare on the
            # identifying name pair, not party/area, which shouldn't differ).
            if not any(e[0] == given and e[1] == full for e in entries):
                entries.append(entry)
                count += 1
        if by_family:
            roster[state] = by_family
    return roster, count


# --- Per-district roster (govbot roster) -----------------------------------
#
# A second, richer output for the `govbot roster` CLI command: one file per
# jurisdiction, one entry per *current* legislator, keyed by the seat they hold
# rather than by surname. `govbot index people` uses it to tie bill sponsors to
# a person (name + chamber + district), and Congress to a bioguide id.
#
#   {"schema": 1, "state": "wy", "generated_at": "...",
#    "people": [{"ocd_person", "name", "given", "family", "other_names": [],
#                "party", "chamber": "upper"|"lower", "district", "start",
#                "bioguide"?}]}
#
# `district` is exactly what Open States writes ("62A", "7"). For Congress
# (us.json) each person also carries `state` (two-letter, lowercase), and
# `district` is the House district number ("4"), "at-large", or null for a
# senator (a senator's seat is the state itself).

ROSTER_SCHEMA = 1

_STATE_ABBR = {
    "alabama": "al", "alaska": "ak", "arizona": "az", "arkansas": "ar",
    "california": "ca", "colorado": "co", "connecticut": "ct", "delaware": "de",
    "florida": "fl", "georgia": "ga", "hawaii": "hi", "idaho": "id",
    "illinois": "il", "indiana": "in", "iowa": "ia", "kansas": "ks",
    "kentucky": "ky", "louisiana": "la", "maine": "me", "maryland": "md",
    "massachusetts": "ma", "michigan": "mi", "minnesota": "mn",
    "mississippi": "ms", "missouri": "mo", "montana": "mt", "nebraska": "ne",
    "nevada": "nv", "new hampshire": "nh", "new jersey": "nj",
    "new mexico": "nm", "new york": "ny", "north carolina": "nc",
    "north dakota": "nd", "ohio": "oh", "oklahoma": "ok", "oregon": "or",
    "pennsylvania": "pa", "rhode island": "ri", "south carolina": "sc",
    "south dakota": "sd", "tennessee": "tn", "texas": "tx", "utah": "ut",
    "vermont": "vt", "virginia": "va", "washington": "wa",
    "west virginia": "wv", "wisconsin": "wi", "wyoming": "wy",
    "district of columbia": "dc", "puerto rico": "pr", "guam": "gu",
    "american samoa": "as", "northern mariana islands": "mp",
    "u.s. virgin islands": "vi", "virgin islands": "vi",
}


def _s(v):
    return str(v).strip() if v else ""


def _is_current(role, today):
    """A role is current when it has no end_date or one on/after ``today``."""
    end = _s(role.get("end_date"))
    return not end or end >= today


def _federal_seat(role):
    """(state, district) for a Congress role. House: "NY-7" -> ("ny","7"),
    "ND-AL" -> ("nd","at-large"). Senate: "Indiana" or "IN" -> ("in", None)."""
    district = _s(role.get("district"))
    if (role.get("type") or "").strip().lower() == "upper":
        key = district.lower()
        return (key if len(key) == 2 else _STATE_ABBR.get(key, "")), None
    m = re.match(r"^([A-Za-z]{2})-(\w+)$", district)
    if not m:
        return "", district or None
    num = "at-large" if m.group(2).upper() == "AL" else m.group(2)
    return m.group(1).lower(), num


def _district_key(d):
    """Sort districts numerically when they are numbers ("2" < "10" < "10A")."""
    m = re.match(r"^(\d+)(.*)$", d or "")
    return (0, int(m.group(1)), m.group(2)) if m else (1, 0, d or "")


def load_district_person(path, today, federal=False):
    """One YAML -> one roster entry for the person's current seat, or None
    (unparseable, no name, no current legislative role)."""
    try:
        doc = yaml.safe_load(path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        print(f"warning: could not parse {path}: {exc}", file=sys.stderr)
        return None
    if not isinstance(doc, dict):
        return None
    name = _s(doc.get("name"))
    family = _s(doc.get("family_name"))
    ocd = _s(doc.get("id"))
    roles = [r for r in (doc.get("roles") or [])
             if isinstance(r, dict)
             and (r.get("type") or "").strip().lower() in ("upper", "lower")
             and _is_current(r, today)]
    if not (name and family and ocd and roles):
        return None
    role = max(roles, key=lambda r: _s(r.get("start_date")))
    party_row = _current(doc.get("party"))
    entry = {
        "ocd_person": ocd,
        "name": name,
        "given": _s(doc.get("given_name")),
        "family": family,
        "other_names": sorted({_s(o.get("name")) for o in (doc.get("other_names") or [])
                               if isinstance(o, dict) and _s(o.get("name"))} - {name}),
        "party": _s(party_row.get("name")) if party_row else "",
        "chamber": role["type"].strip().lower(),
        "start": _s(role.get("start_date")),
    }
    if federal:
        entry["state"], entry["district"] = _federal_seat(role)
        if not entry["state"]:
            return None
    else:
        entry["district"] = _s(role.get("district"))
    for ident in doc.get("other_identifiers") or []:
        if isinstance(ident, dict) and _s(ident.get("scheme")) == "bioguide" and _s(ident.get("identifier")):
            entry["bioguide"] = _s(ident["identifier"])
            break
    return entry


def build_by_district(people_dir, today=None):
    """Walk data/<state>/legislature/*.yml into {jurisdiction: [entry, ...]}.
    Congress (data/us) is written as "us". Entries are sorted so output is
    byte-stable for the same input."""
    today = today or datetime.date.today().isoformat()
    data_dir = Path(people_dir) / "data"
    out = {}
    for state_dir in sorted(p for p in data_dir.glob("*") if p.is_dir()):
        leg_dir = state_dir / "legislature"
        if not leg_dir.is_dir():
            continue
        federal = state_dir.name == "us"
        people = [e for e in (load_district_person(y, today, federal)
                              for y in sorted(leg_dir.glob("*.yml"))) if e]
        people.sort(key=lambda e: (e["chamber"], e.get("state", ""),
                                   _district_key(e["district"] or ""),
                                   e["family"].lower(), e["given"].lower(),
                                   e["ocd_person"]))
        if people:
            out[state_dir.name] = people
    return out


def write_by_district(people_dir, outdir, generated_at=None, today=None):
    """Write <outdir>/<state>.json for every jurisdiction; returns the count of
    people written."""
    generated_at = generated_at or datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    outdir = Path(outdir)
    outdir.mkdir(parents=True, exist_ok=True)
    total = 0
    for state, people in build_by_district(people_dir, today).items():
        doc = {"schema": ROSTER_SCHEMA, "state": state,
               "generated_at": generated_at, "people": people}
        (outdir / f"{state}.json").write_text(
            json.dumps(doc, ensure_ascii=False, sort_keys=True, indent=1) + "\n",
            encoding="utf-8")
        total += len(people)
    return total


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--people-dir", required=True,
                    help="Path to a checkout of github.com/openstates/people")
    ap.add_argument("--output", required=True, help="Where to write people.json")
    ap.add_argument("--by-district", metavar="OUTDIR",
                    help="Also write the per-district roster (<state>.json, us.json) "
                         "for `govbot roster` into this directory")
    args = ap.parse_args(argv)

    roster, count = build_roster(args.people_dir)
    if count == 0:
        print("error: no legislators found; refusing to overwrite committed roster",
              file=sys.stderr)
        return 1

    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)
    # Compact but stable: sorted keys so diffs stay readable across rebuilds.
    out.write_text(json.dumps(roster, ensure_ascii=False, sort_keys=True,
                              separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"wrote {out} — {count} legislators across {len(roster)} jurisdictions")
    if args.by_district:
        n = write_by_district(args.people_dir, args.by_district)
        print(f"wrote per-district roster to {args.by_district} — {n} current legislators")
    return 0


if __name__ == "__main__":
    sys.exit(main())
