#!/usr/bin/env python3
"""Chicago City Council, current term, in govbot's bill layout.

Reads DataMade's nightly SQLite of the Chicago City Council (Open Civic Data tables, scraped from
the City Clerk's eLMS) and writes one folder per bill, like the state data repos:

    <out>/country:us/state:il/place:chicago/sessions/2023/bills/<ID>/
        metadata.json  action_logs.jsonl  vote_event_logs.jsonl

Credit: the data is gathered by DataMade's chicago-council-scrapers (the data behind Councilmatic,
https://chicago.councilmatic.org/) from the City Clerk's eLMS records. This script only reshapes it.

    python3 scripts/build_chi_council.py --db chicago_council.db --out ./chicago-legislation [--limit 50]

Get the database (about 1 GB zipped, 3.8 GB open):
    gh release download nightly -R datamade/chicago-council-scrapers -p chicago_council.db.zip

Source of truth: DataMade's database is canonical for the council's bills, votes and people (it is the
one with the roll calls). To agree with the site's scripts/build_chicago_matters.py, a bill is keyed by
its record number (DataMade's identifier, e.g. O2026-0030567), carries the Clerk's eLMS matter id
(extras.matter_id) in other_identifiers, and links first to the Clerk's matter page; the session is the
site's "2023-2027" (the term, 2023-05-15 to 2027-05-15; DataMade calls it "2023").
Roll-call voter names are DataMade's ("Moreno, Proco Joe") with the OCD person id as voter_id. A row
with no id is matched by exact name to the one alderperson of that name seated on the vote date; names
that match nobody or two people are left empty and counted in the summary. Stdlib only.
Tested offline by test_build_chi_council.py.
"""

import argparse
import collections
import datetime
import json
import os
import re
import sqlite3
import sys
from pathlib import Path

CREDIT = "Data: DataMade chicago-council-scrapers (Councilmatic) from the Chicago City Clerk's eLMS records"
JURISDICTION = {"id": "ocd-jurisdiction/country:us/state:il/place:chicago/government", "name": "Chicago",
                "classification": "city", "division_id": "ocd-division/country:us/state:il/place:chicago"}
LAYOUT = Path("country:us") / "state:il" / "place:chicago" / "sessions"
CLERK_NOTE = "Chicago City Clerk"
MATTER_PAGE = "https://chicityclerkelms.chicago.gov/Matter/?matterId="  # same page build_chicago_matters.py links
SESSION = "2023-2027"  # the site's name for the term; DataMade's legislative session identifier is "2023"
DB_SESSION = "2023"
OPTIONS = {"yes", "no", "abstain", "absent", "excused", "not voting", "paired", "other"}  # the vote schema's enum


def jl(value, default):
    """A JSON-text column as a Python value."""
    try:
        return json.loads(value) if value else default
    except (TypeError, ValueError):
        return default


def folder_name(identifier: str) -> str:
    """A bill's folder: its identifier without spaces or path characters (SO2026-0001234, O2025-123)."""
    return re.sub(r"[^A-Za-z0-9._-]+", "", identifier or "")


def slug(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", (text or "").lower()).strip("_")[:60]


def stamp(date: str) -> str:
    """2026-12-08 -> 20261208T000000Z (a full timestamp is kept as is, compacted)."""
    d = (date or "").replace("-", "").replace(":", "")
    d = re.sub(r"[+.].*$", "", d).replace("Z", "")
    if "T" not in d:
        d = d + "T000000"
    return d[:15] + "Z"


def when(date: str) -> str:
    """A date as the ISO timestamp the other repos carry; 'no_date' when the action has none (the action schema's word)."""
    return date if "T" in (date or "") else (date + "T00:00:00+00:00" if date else "no_date")


def bill_sources(db, bill, bid):
    """The Clerk's matter page first (when DataMade knows the matter id), then DataMade's own source links to the Clerk's pages."""
    out = []
    matter = jl(bill["extras"], {}).get("matter_id")
    if matter:
        out.append({"url": MATTER_PAGE + matter, "note": "Chicago City Clerk (eLMS)"})
    out += [{"url": s["url"], "note": s["note"] or CLERK_NOTE} for s in db.execute("select * from billsource where bill_id=? order by url", (bid,))]
    return out


def build_bill(db: sqlite3.Connection, bill: sqlite3.Row, session: str, resolve) -> tuple[dict, list, list]:
    """(metadata, action log lines, vote log lines) for one bill row. resolve(name, date) -> voter id or ''."""
    bid, ident = bill["id"], bill["identifier"]
    q = lambda sql: db.execute(sql, (bid,)).fetchall()
    org = {"classification": "legislature"}
    org_id = "~" + json.dumps(org)
    srcs = bill_sources(db, bill, bid)
    extras = jl(bill["extras"], {})
    actions, alog = [], []
    for a in q('select * from billaction where bill_id=? order by date, "order", id'):
        classes = jl(a["classification"], [])
        actions.append({"description": a["description"], "date": when(a["date"]), "organization_id": org_id,
                        "classification": classes, "related_entities": [], "order": a["order"]})
        alog.append({"id": f'{stamp(a["date"])}_{slug(a["description"])}_{a["order"]}', "first_seen": None, "chamber": "legislature",
                     "action": {"description": a["description"], "occurred_at": when(a["date"]), "jurisdiction_id": org_id, "session_id": session,
                                "entity_type": "bill", "classifications": classes, "related_entities": [], "sources": srcs},
                     "bill_id": folder_name(ident)})
    spons = [{"name": s["name"], "classification": (s["classification"] or "").lower(), "entity_type": s["entity_type"] or "person",
              "primary": bool(s["primary"]), "person_id": s["person_id"], "organization_id": s["organization_id"]}
             for s in q("select * from billsponsorship where bill_id=? order by name, id")]
    versions = [{"note": v["note"], "date": v["date"], "classification": "",
                 "links": [{"url": l["url"], "media_type": l["media_type"]} for l in db.execute("select * from billversionlink where version_id=? order by url", (v["id"],))]}
                for v in q("select * from billversion where bill_id=? order by date, id")]
    documents = [{"note": d["note"], "date": d["date"], "classification": "",
                  "links": [{"url": l["url"], "media_type": l["media_type"]} for l in db.execute("select * from billdocumentlink where document_id=? order by url", (d["id"],))]}
                 for d in q("select * from billdocument where bill_id=? order by date, id")]
    ids = [{"identifier": i["identifier"]} for i in q("select * from billidentifier where bill_id=? order by identifier")] + [{"identifier": bid}]
    if extras.get("matter_id"):
        ids.append({"identifier": extras["matter_id"], "scheme": "chicago_clerk_matter_id"})
    last = max([a["date"] for a in q("select date from billaction where bill_id=?") if a["date"]] or [""])
    meta = {"legislative_session": session, "identifier": ident, "title": bill["title"], "from_organization": org_id,
            "classification": jl(bill["classification"], []), "subject": jl(bill["subject"], []), "abstracts": [],
            "other_titles": [], "other_identifiers": ids,
            "actions": actions, "sponsorships": spons, "related_bills": [], "versions": versions, "documents": documents,
            "citations": [], "sources": srcs, "extras": extras, "jurisdiction": JURISDICTION,
            "_processing": {"credit": CREDIT, "latest_action_date": last}}
    vlog = []
    for v in q("select * from voteevent where bill_id=? order by start_date, id"):
        votes = []
        for p in db.execute("select * from personvote where vote_event_id=? order by voter_name, id", (v["id"],)):
            votes.append({"option": p["option"] if p["option"] in OPTIONS else "other", "voter_name": p["voter_name"],
                          "voter_id": p["voter_id"] or resolve(p["voter_name"], v["start_date"]), "note": p["note"] or ""})
        counts = [{"option": c["option"] if c["option"] in OPTIONS else "other", "value": c["value"]}
                  for c in db.execute("select option, value from votecount where vote_event_id=? order by option", (v["id"],))]
        if not counts:  # no tally from DataMade: count the roll call itself
            tally = collections.Counter(x["option"] for x in votes)
            counts = [{"option": o, "value": n} for o, n in sorted(tally.items())]
        vsrc = ([srcs[0]] if extras.get("matter_id") else []) + [{"url": s["url"], "note": s["note"] or CLERK_NOTE}
                                                                   for s in db.execute("select * from votesource where vote_event_id=? order by url", (v["id"],))]
        vsrc = vsrc or srcs
        vlog.append({"id": f'{stamp(v["start_date"])}_{slug(v["motion_text"])}_{v["id"][-8:]}', "first_seen": None, "chamber": "legislature",
                     "vote_event": {"identifier": v["identifier"] or "", "motion_text": v["motion_text"], "motion_classification": jl(v["motion_classification"], []),
                                    "start_date": when(v["start_date"]), "result": v["result"], "organization": org_id, "legislative_session": session,
                                    "bill": bid, "bill_action": v["bill_action_id"], "bill_identifier": folder_name(ident), "votes": votes,
                                    "counts": counts, "sources": vsrc, "extras": {}},
                     "bill_id": folder_name(ident)})
    return meta, alog, vlog


class Voters:
    """Finds the voter id for a vote row that has none: the one alderperson of that exact name seated on the vote date."""

    def __init__(self, db):
        self.seats = collections.defaultdict(set)  # name -> {(person id, start, end)}
        for r in db.execute("select p.id, p.name, m.start_date, m.end_date from membership m join person p on p.id=m.person_id "
                            "join post po on po.id=m.post_id where po.role='Alderman'"):
            self.seats[r["name"]].add((r["id"], r["start_date"] or "0000", r["end_date"] or "9999"))
        self.stats = collections.Counter()

    def __call__(self, name: str, date: str) -> str:
        day = (date or "")[:10]
        ids = {i for i, start, end in self.seats.get(name, ()) if start <= day <= end}
        if len(ids) == 1:
            self.stats["matched"] += 1
            return next(iter(ids))
        self.stats["ambiguous" if len(ids) > 1 else "unmatched"] += 1
        return ""


def convert(db_path: Path, out: Path, session: str = SESSION, limit: int = 0, force: bool = False, db_session: str = DB_SESSION) -> tuple[int, collections.Counter]:
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    voters = Voters(db)
    sql = ("select b.* from bill b join legislativesession s on s.id=b.legislative_session_id where s.identifier=? "
           "order by b.identifier, b.id" + (f" limit {int(limit)}" if limit else ""))
    rows = db.execute(sql, (db_session,)).fetchall()
    if not rows:
        raise SystemExit(f"error: no bills in legislative session {db_session!r} (DataMade's identifier, e.g. 2023 for the 2023-2027 term)")
    root = out / LAYOUT / session / "bills"
    if root.exists() and any(root.iterdir()) and not force:
        raise SystemExit(f"error: {root} is not empty; use --force to rewrite it (bills are replaced, nothing else is removed)")
    seen: dict[str, str] = {}
    n = 0
    for bill in rows:
        name = folder_name(bill["identifier"])
        if not name:
            continue
        if name.lower() in seen:
            raise SystemExit(f"error: bills {seen[name.lower()]!r} and {bill['identifier']!r} would share the folder {name!r}")
        seen[name.lower()] = bill["identifier"]
        meta, alog, vlog = build_bill(db, bill, session, voters)
        d = root / name
        d.mkdir(parents=True, exist_ok=True)
        (d / "metadata.json").write_text(json.dumps(meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        for fname, lines in (("action_logs.jsonl", alog), ("vote_event_logs.jsonl", vlog)):
            if lines:
                (d / fname).write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in lines), encoding="utf-8")
            elif (d / fname).exists():
                (d / fname).unlink()  # a rerun must not keep a log the data no longer has
        n += 1
    (out / "README.md").write_text(f"# Chicago City Council, {session} term\n\n{CREDIT}. Reshaped into govbot's bill layout by scripts/build_chi_council.py.\n", encoding="utf-8")
    return n, voters.stats


def display_name(name: str) -> str:
    """"Moreno, Proco Joe" -> "Proco Joe Moreno"; "Burnett, Jr., Walter" -> "Walter Burnett Jr."."""
    parts = [x.strip() for x in (name or "").split(",")]
    if len(parts) == 2:
        return f"{parts[1]} {parts[0]}".strip()
    if len(parts) == 3:
        return f"{parts[2]} {parts[0]} {parts[1]}".strip()
    return name or ""


def seated_since(terms: list[tuple[str, str]], start: str) -> str:
    """When an alderperson took their seat, from all their Alderman memberships (start, end), given the
    current one's start. Memberships that follow one another (a new one starting within a week of the
    last one's end, as at a new term) are one stay, and it began at the first. A gap before the
    current one means DataMade is missing rows (Reilly has 2007-2019 then 2022-2027, though he held
    the 42nd throughout), so when they took the seat is not known: "" rather than a date years late."""
    if not start:
        return ""
    since = start
    for s, e in sorted(((s or "", e or "") for s, e in terms if (s or "") < start), reverse=True):
        if not e:
            continue  # an open earlier row says nothing about when it ended
        gap = (datetime.date.fromisoformat(since[:10]) - datetime.date.fromisoformat(e[:10])).days
        if gap > 7:
            return ""
        since = s or ""
        if not since:
            return ""
    return since


def current_alders(db_path: Path, today: str) -> list[dict]:
    """The seated ward aldermen: ward, name, photo and OCD ids (people.json style), ordered by ward.

    A ward whose last term has ended with no new one in DataMade's database yet (DataMade lagging
    behind a new council, as on 2027-05-17) keeps that last alderperson, marked "held_over": the
    roster stays as it was rather than the build failing. main() warns about each one."""
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    # A term counts through its end date, its last day (DataMade's 2027-05-16 for the 2023 council).
    rows = db.execute("select p.id pid, p.name, p.image, po.label, po.division_id, m.start_date, m.end_date from membership m "
                      "join person p on p.id=m.person_id join post po on po.id=m.post_id "
                      "where po.role='Alderman' and coalesce(nullif(m.end_date,''),'9999')>=? and coalesce(nullif(m.start_date,''),'0000')<=? "
                      "order by coalesce(m.start_date,''), p.id", (today, today)).fetchall()  # latest start last, so a mid-term replacement wins the ward
    out = {}
    ended = db.execute("select p.id pid, p.name, p.image, po.label, po.division_id, m.start_date, m.end_date from membership m "
                       "join person p on p.id=m.person_id join post po on po.id=m.post_id "
                       "where po.role='Alderman' and nullif(m.end_date,'') is not null and m.end_date<? "
                       "order by m.end_date, coalesce(m.start_date,''), p.id", (today,)).fetchall()  # the latest term last
    for held_over, rs in ((True, ended), (False, rows)):  # a current term replaces an ended one
        for r in rs:
            add_alder(out, r, held_over)
    if sorted(out) != list(range(1, 51)):
        raise SystemExit(f"error: expected exactly wards 1-50, found {len(out)} (missing: {sorted(set(range(1, 51)) - set(out))})")
    for a in out.values():
        terms = db.execute("select m.start_date, m.end_date from membership m join post po on po.id=m.post_id "
                           "where po.role='Alderman' and m.person_id=?", (a["ocd_id"],)).fetchall()
        a["term_start"] = seated_since([(t[0], t[1]) for t in terms], a["term_start"] or "")
    return [out[w] for w in sorted(out)]


def add_alder(out: dict, r, held_over: bool) -> None:
    digits = re.sub(r"\D", "", r["label"] or "")
    if not digits:
        raise SystemExit(f"error: post label {r['label']!r} has no ward number")
    ward = int(digits)
    out[ward] = {"ward": ward, "name": display_name(r["name"]), "sort_name": r["name"], "ocd_id": r["pid"], "photo": r["image"] or "",
                 "division_id": r["division_id"], "term_start": r["start_date"], "term_end": r["end_date"], "chamber": "alderperson",
                 "source": "Chicago City Council via DataMade chicago-council-scrapers (Councilmatic)", "held_over": held_over}


def split_name(name: str) -> tuple[str, str]:
    """"Moreno, Proco Joe" -> ("Proco Joe", "Moreno"); "Burnett, Jr., Walter" -> ("Walter", "Burnett Jr.")."""
    parts = [x.strip() for x in (name or "").split(",")]
    if len(parts) == 2:
        return parts[1], parts[0]
    if len(parts) == 3:
        return parts[2], f"{parts[0]} {parts[1]}"
    return "", name or ""


def roster_json(alders: list[dict], generated_at: str) -> dict:
    """The seated alderpersons in govbot's roster schema (roster/chi.json): chamber "legislature", district = ward number."""
    people = []
    for a in alders:
        given, family = split_name(a["sort_name"])
        people.append({"ocd_person": a["ocd_id"], "name": a["name"], "given": given, "family": family, "other_names": [a["sort_name"]],
                       "party": "", "chamber": "legislature", "district": str(a["ward"]), "start": a["term_start"] or "",
                       # The last day of the term DataMade records (2027-05-16 for the 2023-2027 council).
                       "end": a.get("term_end") or ""})
    return {"schema": 1, "state": "chi", "generated_at": generated_at, "people": people}


def round_coords(c):
    return [round(c[0], 5), round(c[1], 5)] if isinstance(c[0], (int, float)) else [round_coords(x) for x in c]


def ward_geojson(src: Path, alders: list[dict]) -> dict:
    """The city's ward boundaries (Chicago Data Portal, 2023 map) with each ward's alderperson on it; coordinates to 5 decimals (~1 m)."""
    by_ward = {a["ward"]: a for a in alders}
    feats = []
    for f in json.loads(src.read_text(encoding="utf-8"))["features"]:
        w = int(f["properties"]["ward"])
        a = by_ward.get(w, {})
        feats.append({"type": "Feature", "properties": {"ward": w, "division_id": f"ocd-division/country:us/state:il/place:chicago/ward:{w}",
                                                        "alder": a.get("name", ""), "alder_ocd_id": a.get("ocd_id", "")},
                      "geometry": {"type": f["geometry"]["type"], "coordinates": round_coords(f["geometry"]["coordinates"])}})
    feats.sort(key=lambda x: x["properties"]["ward"])
    return {"type": "FeatureCollection", "name": "Chicago wards (2023 map, City of Chicago Data Portal)", "features": feats}


def warn_held_over(alders: list[dict], today: str) -> None:
    """Says, loudly, which wards kept an alderperson whose term DataMade records as ended: a GitHub
    Actions warning per ward and a section in the job summary when run there, stderr otherwise."""
    held = [a for a in alders if a.get("held_over")]
    if not held:
        return
    head = (f"{len(held)} ward(s) have no current alderperson in DataMade's database on {today}: their last "
            "term has ended and the next isn't recorded yet, so the roster keeps the last one (with that term's end).")
    lines = [f"Ward {a['ward']}: {a['name']}, term ended {a['term_end']}" for a in held]
    gh = os.environ.get("GITHUB_ACTIONS") == "true"
    print(head, file=sys.stderr)
    for line in lines:
        # Escaped as GitHub's workflow commands need (%, CR, LF), so a name can't end the command.
        msg = line.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print(f"::warning title=Chicago roster kept an ended term::{msg}" if gh else f"warning: {line}", file=sys.stderr)
    if gh and os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### :warning: Chicago roster: DataMade is behind\n\n" + head + "\n\n" + "".join(f"- {x}\n" for x in lines))


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--db", required=True, help="chicago_council.db (DataMade nightly)")
    ap.add_argument("--out", required=True, help="folder to write (a data repo root)")
    ap.add_argument("--session", default=SESSION, help="session folder name (default 2023-2027, as on the site)")
    ap.add_argument("--db-session", default=DB_SESSION, help="DataMade's legislative session identifier (default 2023, the current term)")
    ap.add_argument("--force", action="store_true", help="write into a bills folder that already has bills")
    ap.add_argument("--limit", type=int, default=0, help="only the first N bills (testing)")
    ap.add_argument("--wards", help="ward boundaries GeoJSON from the Chicago Data Portal (dataset p293-wvbd, GeoJSON export): also write the ward map with each alderperson on it (see --wards-out, --roster)")
    ap.add_argument("--wards-out", help="where to write the ward map with each alderperson on it (default <out>/lookup/chicago-wards.geojson; the app reads <data>/wards/chicago.geojson)")
    ap.add_argument("--roster", help="where to write the alderperson roster in govbot's roster schema (the app reads <data>/roster/chi.json)")
    ap.add_argument("--today", default="", help="date for 'currently seated' (default: today)")
    args = ap.parse_args(argv)
    if not Path(args.db).exists():
        print(f"error: {args.db} not found", file=sys.stderr)
        return 1
    n, stats = convert(Path(args.db), Path(args.out), args.session, args.limit, args.force, args.db_session)
    print(f"{n} bills written to {args.out}; voter ids filled by name: {stats['matched']}, ambiguous (left empty): {stats['ambiguous']}, unmatched (left empty): {stats['unmatched']}")
    if args.wards:
        today = args.today or datetime.date.today().isoformat()
        alders = current_alders(Path(args.db), today)
        warn_held_over(alders, today)
        wards_out = Path(args.wards_out) if args.wards_out else Path(args.out) / "lookup" / "chicago-wards.geojson"
        wards_out.parent.mkdir(parents=True, exist_ok=True)
        wards_out.write_text(json.dumps(ward_geojson(Path(args.wards), alders), separators=(",", ":")), encoding="utf-8")
        if args.roster:
            Path(args.roster).parent.mkdir(parents=True, exist_ok=True)
            Path(args.roster).write_text(json.dumps(roster_json(alders, datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")), indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"{len(alders)} alderpersons, wards geojson" + (", roster" if args.roster else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
