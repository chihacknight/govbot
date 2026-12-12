#!/usr/bin/env python3
"""Offline test for build_chi_council.py: a tiny DataMade-shaped database becomes govbot's bill layout."""

import json
import sqlite3
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_chi_council as m  # noqa: E402

SCHEMA = """
create table legislativesession(id text, identifier text);
create table bill(id text, identifier text, title text, classification text, subject text, from_organization_id text, legislative_session_id text, extras text);
create table billaction(id text, description text, date text, classification text, "order" int, bill_id text, organization_id text, extras text);
create table billsponsorship(id text, name text, entity_type text, "primary" int, classification text, bill_id text, organization_id text, person_id text);
create table billversion(id text, note text, date text, bill_id text, extras text);
create table billversionlink(id text, media_type text, url text, text text, version_id text);
create table billdocument(id text, note text, date text, bill_id text, extras text);
create table billdocumentlink(id text, media_type text, url text, text text, document_id text);
create table billsource(id text, note text, url text, bill_id text);
create table billidentifier(id text, identifier text, scheme text, note text, bill_id text);
create table voteevent(id text, identifier text, motion_text text, motion_classification text, start_date text, result text, bill_id text, bill_action_id text);
create table personvote(id text, option text, voter_name text, note text, vote_event_id text, voter_id text);
create table person(id text, name text);
"""


def test_convert():
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        db = sqlite3.connect(t / "c.db")
        db.executescript(SCHEMA)
        db.executescript("""
insert into legislativesession values ('s1','2023'),('s0','2019');
insert into bill values ('b1','O2026-0001','Parking ordinance','["ordinance"]','["PARKING"]','o','s1','{"routine": false}'),('b0','O2018-1','Old','[]','[]','o','s0','{}');
insert into billaction values ('a1','Introduced','2026-01-05','["introduction"]',0,'b1','o','{}');
insert into billsponsorship values ('p1','Quinn, Marty','person',1,'Primary','b1',null,'ocd-person/q');
insert into billsource values ('x','web','https://chicago.legistar.com/x','b1');
insert into person values ('ocd-person/q','Quinn, Marty');
insert into voteevent values ('ocd-vote/v1','','Passed','["passage"]','2026-02-01','pass','b1','a1');
insert into personvote values ('1','yes','Quinn, Marty','','ocd-vote/v1','ocd-person/q'),('2','absent','Quinn, Marty','','ocd-vote/v1',null);
""")
        db.commit()
        db.close()
        out = t / "out"
        assert m.convert(t / "c.db", out) == 1, "only the 2023 term's bills"
        d = out / "country:us/state:il/place:chicago/sessions/2023/bills/O2026-0001"
        meta = json.loads((d / "metadata.json").read_text())
        assert meta["identifier"] == "O2026-0001" and meta["sponsorships"][0]["name"] == "Quinn, Marty" and meta["sources"][0]["url"].startswith("https://")
        votes = [json.loads(line) for line in (d / "vote_event_logs.jsonl").read_text().splitlines()]
        assert [v["voter_id"] for v in votes[0]["vote_event"]["votes"]] == ["ocd-person/q", "ocd-person/q"], "a vote without an id is matched by name"
        acts = [json.loads(line) for line in (d / "action_logs.jsonl").read_text().splitlines()]
        assert acts[0]["bill_id"] == "O2026-0001" and acts[0]["action"]["description"] == "Introduced"
    assert m.folder_name("SO2026 -0001/x") == "SO2026-0001x"
    assert m.display_name("Moreno, Proco Joe") == "Proco Joe Moreno" and m.display_name("Burnett, Jr., Walter") == "Walter Burnett Jr."
    assert m.round_coords([[1.123456789, 2.1], [3.0, 4.987654321]]) == [[1.12346, 2.1], [3.0, 4.98765]]


if __name__ == "__main__":
    test_convert()
    print("ok")
