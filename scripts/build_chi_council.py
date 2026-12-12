#!/usr/bin/env python3
"""Chicago City Council, current term, in govbot's bill layout.

Reads DataMade's nightly SQLite of the Chicago City Council (Open Civic Data tables, scraped from
Chicago Legistar) and writes one folder per bill, like the state data repos:

    <out>/country:us/state:il/place:chicago/sessions/2023/bills/<ID>/
        metadata.json  action_logs.jsonl  vote_event_logs.jsonl

Credit: the data is gathered by DataMade's chicago-council-scrapers (the data behind Councilmatic,
https://chicago.councilmatic.org/) from the City Clerk's Legistar. This script only reshapes it.

    python3 scripts/build_chi_council.py --db chicago_council.db --out ./chicago-legislation [--limit 50]

Get the database (about 1 GB zipped, 3.8 GB open):
    gh release download nightly -R datamade/chicago-council-scrapers -p chicago_council.db.zip

The default session is the current term, "2023" (2023-05-15 to 2027-05-15). Stdlib only.
Roll-call voter names are DataMade's ("Moreno, Proco Joe") with the OCD person id as voter_id;
a few rows have no id (the db row for a member appointed mid-term): those are matched to the member
by exact name, so every vote keeps an id. Tested offline by test_build_chi_council.py.
"""

import argparse
import json
import re
import sqlite3
import sys
from pathlib import Path

CREDIT = "Data: DataMade chicago-council-scrapers (Councilmatic) from Chicago Legistar"
JURISDICTION = {"id": "ocd-jurisdiction/country:us/state:il/place:chicago/government", "name": "Chicago",
                "classification": "city", "division_id": "ocd-division/country:us/state:il/place:chicago"}
LAYOUT = Path("country:us") / "state:il" / "place:chicago" / "sessions"
LEGISTAR_NOTE = "Chicago City Clerk (Legistar)"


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
    """A date as the ISO timestamp the other repos carry."""
    return date if "T" in (date or "") else (date + "T00:00:00+00:00" if date else "")


def build_bill(db: sqlite3.Connection, bill: sqlite3.Row, session: str, voter_by_name: dict) -> tuple[dict, list, list]:
    """(metadata, action log lines, vote log lines) for one bill row."""
    bid, ident = bill["id"], bill["identifier"]
    q = lambda sql: db.execute(sql, (bid,)).fetchall()
    org = {"classification": "legislature"}
    org_id = "~" + json.dumps(org)
    actions, alog = [], []
    for a in q("select * from billaction where bill_id=? order by date, \"order\""):
        classes = jl(a["classification"], [])
        actions.append({"description": a["description"], "date": when(a["date"]), "organization_id": org_id,
                        "classification": classes, "related_entities": [], "order": a["order"]})
        alog.append({"id": f'{stamp(a["date"])}_{slug(a["description"])}_{a["order"]}', "first_seen": when(a["date"]), "chamber": "legislature",
                     "action": {"description": a["description"], "occurred_at": when(a["date"]), "jurisdiction_id": org_id, "session_id": session,
                                "entity_type": "bill", "classifications": classes, "related_entities": [], "sources": sources(db, bid)},
                     "bill_id": folder_name(ident)})
    spons = [{"name": s["name"], "classification": (s["classification"] or "").lower(), "entity_type": s["entity_type"] or "person",
              "primary": bool(s["primary"]), "person_id": s["person_id"], "organization_id": s["organization_id"]}
             for s in q("select * from billsponsorship where bill_id=?")]
    versions = [{"note": v["note"], "date": v["date"], "classification": "",
                 "links": [{"url": l["url"], "media_type": l["media_type"]} for l in db.execute("select * from billversionlink where version_id=?", (v["id"],))]}
                for v in q("select * from billversion where bill_id=?")]
    documents = [{"note": d["note"], "date": d["date"], "classification": "",
                  "links": [{"url": l["url"], "media_type": l["media_type"]} for l in db.execute("select * from billdocumentlink where document_id=?", (d["id"],))]}
                 for d in q("select * from billdocument where bill_id=?")]
    extras = jl(bill["extras"], {})
    meta = {"legislative_session": session, "identifier": ident, "title": bill["title"], "from_organization": org_id,
            "classification": jl(bill["classification"], []), "subject": jl(bill["subject"], []), "abstracts": [],
            "other_titles": [], "other_identifiers": [{"identifier": i["identifier"]} for i in q("select * from billidentifier where bill_id=?")] + [{"identifier": bid}],
            "actions": actions, "sponsorships": spons, "related_bills": [], "versions": versions, "documents": documents,
            "citations": [], "sources": sources(db, bid), "extras": extras, "jurisdiction": JURISDICTION, "_processing": {"credit": CREDIT}}
    vlog = []
    for v in q("select * from voteevent where bill_id=? order by start_date"):
        votes = [{"option": p["option"], "voter_name": p["voter_name"], "voter_id": p["voter_id"] or voter_by_name.get(p["voter_name"], ""), "note": p["note"] or ""}
                 for p in db.execute("select * from personvote where vote_event_id=? order by voter_name", (v["id"],))]
        vlog.append({"id": f'{stamp(v["start_date"])}_{slug(v["motion_text"])}_{v["id"][-8:]}', "first_seen": when(v["start_date"]), "chamber": "legislature",
                     "vote_event": {"identifier": v["identifier"] or "", "motion_text": v["motion_text"], "motion_classification": jl(v["motion_classification"], []),
                                    "start_date": when(v["start_date"]), "result": v["result"], "organization": org_id, "legislative_session": session,
                                    "bill": bid, "bill_action": v["bill_action_id"], "bill_identifier": folder_name(ident), "votes": votes}})
    return meta, alog, vlog


def sources(db, bid):
    return [{"url": s["url"], "note": s["note"] or LEGISTAR_NOTE} for s in db.execute("select * from billsource where bill_id=?", (bid,))]


def member_ids(db) -> dict:
    """name -> ocd person id for every person (used for the few votes whose voter_id is empty)."""
    return {r["name"]: r["id"] for r in db.execute("select id, name from person")}


def convert(db_path: Path, out: Path, session: str = "2023", limit: int = 0) -> int:
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    voters = member_ids(db)
    sql = ("select b.* from bill b join legislativesession s on s.id=b.legislative_session_id where s.identifier=? "
           "order by b.identifier" + (f" limit {int(limit)}" if limit else ""))
    root = out / LAYOUT / session / "bills"
    n = 0
    for bill in db.execute(sql, (session,)).fetchall():
        name = folder_name(bill["identifier"])
        if not name:
            continue
        meta, alog, vlog = build_bill(db, bill, session, voters)
        d = root / name
        d.mkdir(parents=True, exist_ok=True)
        (d / "metadata.json").write_text(json.dumps(meta, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        for fname, rows in (("action_logs.jsonl", alog), ("vote_event_logs.jsonl", vlog)):
            if rows:
                (d / fname).write_text("".join(json.dumps(r, ensure_ascii=False) + "\n" for r in rows), encoding="utf-8")
        n += 1
    (out / "README.md").write_text(f"# Chicago City Council, {session} term\n\n{CREDIT}. Reshaped into govbot's bill layout by scripts/build_chi_council.py.\n", encoding="utf-8")
    return n


def display_name(name: str) -> str:
    """"Moreno, Proco Joe" -> "Proco Joe Moreno"; "Burnett, Jr., Walter" -> "Walter Burnett Jr."."""
    parts = [x.strip() for x in (name or "").split(",")]
    if len(parts) == 2:
        return f"{parts[1]} {parts[0]}".strip()
    if len(parts) == 3:
        return f"{parts[2]} {parts[0]} {parts[1]}".strip()
    return name or ""


def current_alders(db_path: Path, today: str) -> list[dict]:
    """The seated ward aldermen: ward, name, photo and OCD ids (people.json style), ordered by ward."""
    db = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    rows = db.execute("select p.id pid, p.name, p.image, po.label, po.division_id, m.start_date, m.end_date from membership m "
                      "join person p on p.id=m.person_id join post po on po.id=m.post_id "
                      "where po.role='Alderman' and (m.end_date='' or m.end_date>?) and m.start_date<=?", (today, today)).fetchall()
    out = {}
    for r in rows:
        ward = int(re.sub(r"\D", "", r["label"]))
        out[ward] = {"ward": ward, "name": display_name(r["name"]), "sort_name": r["name"], "ocd_id": r["pid"], "photo": r["image"] or "",
                     "division_id": r["division_id"], "term_start": r["start_date"], "term_end": r["end_date"], "chamber": "alderperson",
                     "source": "Chicago City Council via DataMade chicago-council-scrapers (Councilmatic)"}
    return [out[w] for w in sorted(out)]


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


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--db", required=True, help="chicago_council.db (DataMade nightly)")
    ap.add_argument("--out", required=True, help="folder to write (a data repo root)")
    ap.add_argument("--session", default="2023", help="legislative session identifier (default: the 2023-2027 term)")
    ap.add_argument("--limit", type=int, default=0, help="only the first N bills (testing)")
    ap.add_argument("--wards", help="ward boundaries GeoJSON from the Chicago Data Portal (dataset p293-wvbd, GeoJSON export): also write lookup/chicago-wards.geojson and lookup/chicago-alders.json")
    ap.add_argument("--today", default="", help="date for 'currently seated' (default: today)")
    args = ap.parse_args(argv)
    if not Path(args.db).exists():
        print(f"error: {args.db} not found", file=sys.stderr)
        return 1
    n = convert(Path(args.db), Path(args.out), args.session, args.limit)
    print(f"{n} bills written to {args.out}")
    if args.wards:
        import datetime
        today = args.today or datetime.date.today().isoformat()
        alders = current_alders(Path(args.db), today)
        look = Path(args.out) / "lookup"
        look.mkdir(parents=True, exist_ok=True)
        (look / "chicago-alders.json").write_text(json.dumps(alders, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        (look / "chicago-wards.geojson").write_text(json.dumps(ward_geojson(Path(args.wards), alders), separators=(",", ":")), encoding="utf-8")
        print(f"lookup: {len(alders)} alderpersons, wards geojson")
    return 0


if __name__ == "__main__":
    sys.exit(main())
