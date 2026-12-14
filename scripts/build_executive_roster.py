#!/usr/bin/env python3
"""Build the executive roster `govbot roster` downloads beside the legislators.

Who holds each elected executive office, from open sources only, each entry with its
source link:

* President and Vice President: unitedstates/congress-legislators ``executive.json``
  (CC0), written as ``us.json``.
* A state's statewide officials (Governor, Lieutenant Governor, Attorney General, ...):
  the CC0 Open States people repo, ``data/<state>/executive/*.yml``.
* A city's Mayor: Open States ``data/<state>/municipalities/*.yml``, for the cities govbot
  has council data for (Chicago).
* Offices no open roster has yet: ``scripts/executive_extra.yml``, where each entry links
  the office's own page and the day it was checked.

Output, one file per jurisdiction, ``<outdir>/<code>.json``::

    {"schema": 1, "state": "il", "generated_at": "...", "officials": [
      {"office": "governor", "label": "Governor", "level": "state", "place": "il",
       "name": "J. B. Pritzker", "given": "J. B.", "family": "Pritzker", "party": "Democratic",
       "ocd_person": "ocd-person/...", "start": "2019-01-14", "end": "2027-01-04",
       "source_url": "https://github.com/openstates/people/blob/main/data/il/executive/...yml",
       "source_note": "Open States people (CC0)"}, ...]}

``level`` is federal, state or city; ``place`` is us, the state code, or the city's code
(chi). ``end`` is the last day of the term as the source writes it, so `govbot` can drop an
entry once it has passed. Only current officials are written; a run that finds none for a
jurisdiction writes nothing for it, so a failed clone never blanks a published file.

Usage:
    python3 scripts/build_executive_roster.py --people-dir /tmp/openstates-people \\
        --congress-executive executive.json --outdir docs/src/roster/executive
"""

import argparse
import datetime
import json
import sys
from pathlib import Path

import yaml

SCHEMA = 1
OPEN_STATES = "https://github.com/openstates/people/blob/main/"
CONGRESS_EXECUTIVE = "https://unitedstates.github.io/congress-legislators/executive.json"

# Open States role type -> (office key, label). Other types (appointed officers such as a
# chief election officer) are left out: Home lists elected officials.
STATE_OFFICES = {
    "governor": ("governor", "Governor"),
    "lt_governor": ("lt_governor", "Lieutenant Governor"),
    "lieutenant governor": ("lt_governor", "Lieutenant Governor"),
    "attorney general": ("attorney_general", "Attorney General"),
    "attorney_general": ("attorney_general", "Attorney General"),
    "secretary of state": ("secretary_of_state", "Secretary of State"),
    "secretary_of_state": ("secretary_of_state", "Secretary of State"),
    "comptroller": ("comptroller", "Comptroller"),
    "treasurer": ("treasurer", "Treasurer"),
}
CITY_OFFICES = {"mayor": ("mayor", "Mayor")}
# The cities govbot has council data for: state -> [(Open States place id, govbot code)].
CITIES = {"il": [("chicago", "chi")]}
ORDER = ["president", "vice_president", "governor", "lt_governor", "attorney_general",
         "secretary_of_state", "comptroller", "treasurer", "mayor", "city_clerk", "city_treasurer"]


def _s(v):
    return str(v).strip() if v is not None else ""


def _current(role, today):
    start, end = _s(role.get("start_date") or role.get("start")), _s(role.get("end_date") or role.get("end"))
    return (not start or start <= today) and (not end or end >= today)


def _party(doc):
    rows = [r for r in (doc.get("party") or []) if isinstance(r, dict)]
    live = [r for r in rows if not _s(r.get("end_date"))] or rows
    return _s(max(live, key=lambda r: _s(r.get("start_date"))).get("name")) if live else ""


def _open_states(path, people_dir, today, offices, jurisdiction, level, place):
    """One Open States YAML -> an official entry for a current role in `offices`, or None."""
    try:
        doc = yaml.safe_load(path.read_text(encoding="utf-8"))
    except Exception as exc:  # noqa: BLE001
        print(f"warning: could not parse {path}: {exc}", file=sys.stderr)
        return None
    if not isinstance(doc, dict) or not _s(doc.get("name")):
        return None
    roles = [r for r in (doc.get("roles") or []) if isinstance(r, dict)
             and _s(r.get("type")).lower() in offices
             and _s(r.get("jurisdiction")) == jurisdiction and _current(r, today)]
    if not roles:
        return None
    role = max(roles, key=lambda r: _s(r.get("start_date")))
    office, label = offices[_s(role["type"]).lower()]
    return {
        "office": office, "label": label, "level": level, "place": place,
        "name": _s(doc["name"]), "given": _s(doc.get("given_name")), "family": _s(doc.get("family_name")),
        "party": _party(doc), "ocd_person": _s(doc.get("id")),
        "start": _s(role.get("start_date")), "end": _s(role.get("end_date")),
        "source_url": OPEN_STATES + path.relative_to(people_dir).as_posix(),
        "source_note": "Open States people (CC0)",
    }


def from_open_states(people_dir, state, today):
    people_dir = Path(people_dir)
    base = people_dir / "data" / state
    out = []
    gov = f"ocd-jurisdiction/country:us/state:{state}/government"
    for y in sorted((base / "executive").glob("*.yml")):
        e = _open_states(y, people_dir, today, STATE_OFFICES, gov, "state", state)
        if e:
            out.append(e)
    for place_id, code in CITIES.get(state, []):
        city = f"ocd-jurisdiction/country:us/state:{state}/place:{place_id}/government"
        for y in sorted((base / "municipalities").glob("*.yml")):
            e = _open_states(y, people_dir, today, CITY_OFFICES, city, "city", code)
            if e:
                out.append(e)
    return out


def from_congress_executive(path, today):
    """President and Vice President now in office, from congress-legislators executive.json."""
    out = []
    for p in json.loads(Path(path).read_text(encoding="utf-8")):
        n = p.get("name") or {}
        for t in p.get("terms") or []:
            kind = {"prez": ("president", "President"), "viceprez": ("vice_president", "Vice President")}.get(t.get("type"))
            if not kind or not _current(t, today):
                continue
            full = _s(n.get("official_full")) or " ".join(x for x in (_s(n.get("first")), _s(n.get("middle")), _s(n.get("last"))) if x)
            entry = {"office": kind[0], "label": kind[1], "level": "federal", "place": "us",
                     "name": full, "given": _s(n.get("nickname")) or _s(n.get("first")), "family": _s(n.get("last")),
                     "party": _s(t.get("party")), "start": _s(t.get("start")), "end": _s(t.get("end")),
                     "source_url": CONGRESS_EXECUTIVE, "source_note": "unitedstates/congress-legislators (CC0)"}
            bioguide = _s((p.get("id") or {}).get("bioguide"))
            if bioguide:
                entry["bioguide"] = bioguide
            out.append(entry)
    return out


# A checked-in entry this close to its term's end is due a check: warn ahead, not after.
DUE_DAYS = 30


def check_due(path, today):
    """Lines for the checked-in entries whose term has ended or ends within DUE_DAYS, as GitHub
    warnings (they show in the run's summary), so an office never drops out of the published
    roster unnoticed."""
    soon = (datetime.date.fromisoformat(today) + datetime.timedelta(days=DUE_DAYS)).isoformat()
    entries = yaml.safe_load(Path(path).read_text(encoding="utf-8")) or []
    out = []
    for e in entries:
        end = _s(e.get("end"))
        if end and _followed(e, entries):
            continue
        if end and end < today:
            out.append(f"::warning file={path}::{e.get('name')} ({e.get('label')}): the term ended {end}, so the office is left out of the published roster. Check the office's page and update the entry.")
        elif end and end <= soon:
            out.append(f"::warning file={path}::{e.get('name')} ({e.get('label')}): the term ends {end}. Check the office's page for who holds it next and update the entry before then.")
    return out


def _followed(e, entries):
    """Whether the next term of this entry's office is checked in too: an entry for the same
    office whose term starts after this one ends (the day after, or later)."""
    return any(_s(x.get("place")) == _s(e.get("place")) and _s(x.get("city")) == _s(e.get("city"))
               and _s(x.get("office")) == _s(e.get("office")) and _s(x.get("start")) > _s(e.get("end"))
               for x in entries)


def from_extra(path, today):
    """The checked-in entries, by jurisdiction. An entry whose term has ended is left out (and
    check_due warns about it unless the next term is in). One whose term hasn't started yet is
    kept: the published roster then holds both terms, and `govbot audit` shows whoever is in
    office on the day, so a handover needs no deploy that day."""
    out = {}
    for e in yaml.safe_load(Path(path).read_text(encoding="utf-8")) or []:
        end = _s(e.get("end"))
        if end and end < today:
            continue
        place = _s(e.get("city")) or _s(e["place"])
        entry = {"office": _s(e["office"]), "label": _s(e["label"]), "level": _s(e["level"]), "place": place,
                 "name": _s(e["name"]), "given": _s(e.get("given")), "family": _s(e.get("family")),
                 "party": _s(e.get("party")), "start": _s(e.get("start")), "end": _s(e.get("end")),
                 "source_url": _s(e["source_url"]), "source_note": " ".join(_s(e["source_note"]).split()),
                 "checked": _s(e["checked"])}
        out.setdefault(_s(e["place"]), []).append(entry)
    return out


def _order(e):
    return (ORDER.index(e["office"]) if e["office"] in ORDER else len(ORDER), e["start"], e["name"])


def build(people_dir, congress_executive, extra, today=None):
    """{code: [official, ...]}: us from congress-legislators, each state from Open States plus
    the checked-in entries for offices Open States lacks."""
    today = today or datetime.date.today().isoformat()
    out = {}
    if congress_executive:
        us = from_congress_executive(congress_executive, today)
        if us:
            out["us"] = sorted(us, key=_order)
    extras = from_extra(extra, today) if extra else {}
    data = Path(people_dir) / "data"
    states = sorted({p.name for p in data.glob("*") if (p / "executive").is_dir() and p.name != "us"} | set(extras))
    for state in states:
        found = from_open_states(people_dir, state, today) if (data / state).is_dir() else []
        have = {(e["place"], e["office"]) for e in found}
        found += [e for e in extras.get(state, []) if (e["place"], e["office"]) not in have]
        if found:
            out[state] = sorted(found, key=_order)
    return out


def write(outdir, rosters, generated_at=None):
    generated_at = generated_at or datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    outdir = Path(outdir)
    outdir.mkdir(parents=True, exist_ok=True)
    for code, officials in rosters.items():
        doc = {"schema": SCHEMA, "state": code, "generated_at": generated_at, "officials": officials}
        (outdir / f"{code}.json").write_text(json.dumps(doc, ensure_ascii=False, sort_keys=True, indent=1) + "\n", encoding="utf-8")
    return sum(len(v) for v in rosters.values())


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--people-dir", required=True, help="A checkout of github.com/openstates/people")
    ap.add_argument("--congress-executive", help="congress-legislators executive.json (President and Vice President)")
    ap.add_argument("--extra", default=str(Path(__file__).with_name("executive_extra.yml")),
                    help="Checked-in entries for offices no open roster has (default: scripts/executive_extra.yml)")
    ap.add_argument("--outdir", required=True, help="Where to write <code>.json")
    args = ap.parse_args(argv)
    today = datetime.date.today().isoformat()
    rosters = build(args.people_dir, args.congress_executive, args.extra, today)
    if not rosters:
        print("error: no executive officials found; writing nothing", file=sys.stderr)
        return 1
    n = write(args.outdir, rosters)
    print(f"wrote executive roster to {args.outdir}: {n} officials in {', '.join(sorted(rosters))}")
    due = check_due(args.extra, today) if args.extra else []
    for line in due:
        print(line)
    # Written either way (the rest is current); a nonzero exit makes the deploy step say so too.
    return 3 if due else 0


if __name__ == "__main__":
    sys.exit(main())
