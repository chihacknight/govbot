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
create table legislativesession(id text, identifier text, start_date text);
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
create table person(id text, name text, image text);
create table votecount(id text, option text, value int, vote_event_id text);
create table votesource(id text, note text, url text, vote_event_id text);
create table membership(id text, person_id text, post_id text, start_date text, end_date text);
create table post(id text, label text, role text, division_id text);
"""


def test_convert():
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        db = sqlite3.connect(t / "c.db")
        db.executescript(SCHEMA)
        db.executescript("""
insert into legislativesession(id, identifier) values ('s1','2023'),('s0','2019');
insert into bill values ('b1','O2026-0001','Parking ordinance','["ordinance"]','["PARKING"]','o','s1','{"routine": false, "matter_id": "GUID-1"}'),('b0','O2018-1','Old','[]','[]','o','s0','{}');
insert into billaction values ('a1','Introduced','2026-01-05','["introduction"]',0,'b1','o','{}');
insert into billsponsorship values ('p1','Quinn, Marty','person',1,'Primary','b1',null,'ocd-person/q');
insert into billsource values ('x','web','https://chicago.legistar.com/x','b1');
insert into person values ('ocd-person/q','Quinn, Marty',''),('ocd-person/q2','Quinn, Marty',''),('ocd-person/r','Reilly, Brendan','x.jpg');
insert into post values ('w1','Ward 11','Alderman','d11'),('w2','Ward 42','Alderman','d42');
insert into membership values ('m1','ocd-person/q','w1','2023-05-15','2027-05-16'),('m2','ocd-person/q2','w1','2001-01-01','2002-01-01'),('m3','ocd-person/r','w2',null,null);
insert into votecount values ('c1','yes',1,'ocd-vote/v1');
insert into votesource values ('vs','','https://chicago.legistar.com/vote','ocd-vote/v1');
insert into voteevent values ('ocd-vote/v1','','Passed','["passage"]','2026-02-01','pass','b1','a1');
insert into personvote values ('1','yes','Quinn, Marty','','ocd-vote/v1','ocd-person/q'),('2','absent','Quinn, Marty','','ocd-vote/v1',null);
""")
        db.commit()
        db.close()
        out = t / "out"
        n, stats = m.convert(t / "c.db", out)
        assert n == 1 and stats["matched"] == 1, "only the 2023 term's bills; the nameless vote is matched to the member seated that day"
        d = out / "country:us/state:il/place:chicago/sessions/2023-2027/bills/O2026-0001"
        meta = json.loads((d / "metadata.json").read_text())
        assert meta["identifier"] == "O2026-0001" and meta["sponsorships"][0]["name"] == "Quinn, Marty" and meta["sources"][0]["url"].startswith("https://")
        votes = [json.loads(line) for line in (d / "vote_event_logs.jsonl").read_text().splitlines()]
        assert [v["voter_id"] for v in votes[0]["vote_event"]["votes"]] == ["ocd-person/q", "ocd-person/q"], "a vote without an id is matched by name"
        ev = votes[0]["vote_event"]
        assert ev["counts"] == [{"option": "yes", "value": 1}] and ev["extras"] == {} and ev["sources"][0]["url"] == m.MATTER_PAGE + "GUID-1", "counts, sources (Clerk page first) and extras are all there"
        assert meta["legislative_session"] == "2023-2027" and {"identifier": "GUID-1", "scheme": "chicago_clerk_matter_id"} in meta["other_identifiers"]
        assert votes[0]["first_seen"] is None
        try:
            m.convert(t / "c.db", out)
            raise AssertionError("a non-empty folder must be refused")
        except SystemExit:
            pass
        assert m.convert(t / "c.db", out, force=True)[0] == 1
        acts = [json.loads(line) for line in (d / "action_logs.jsonl").read_text().splitlines()]
        assert acts[0]["bill_id"] == "O2026-0001" and acts[0]["action"]["description"] == "Introduced"
    with tempfile.TemporaryDirectory() as t2:  # the roster needs exactly 50 wards, and a NULL date is not a dropped member
        db2 = Path(t2) / "c.db"
        c2 = sqlite3.connect(db2)
        c2.executescript(SCHEMA)
        c2.execute("insert into post values ('w','Ward 42','Alderman','d')")
        c2.execute("insert into person values ('p','Reilly, Brendan','')")
        c2.execute("insert into membership values ('m','p','w',null,null)")
        c2.commit()
        c2.close()
        try:
            m.current_alders(db2, "2026-12-01")
            raise AssertionError("one ward is not fifty")
        except SystemExit:
            pass
    assert m.folder_name("SO2026 -0001/x") == "SO2026-0001x"
    assert m.split_name("Moreno, Proco Joe") == ("Proco Joe", "Moreno") and m.split_name("Burnett, Jr., Walter") == ("Walter", "Burnett Jr.")
    r = m.roster_json([{"ward": 42, "name": "Ann Alder", "sort_name": "Alder, Ann", "ocd_id": "ocd-person/a42", "term_start": "2019-05-20"}], "t")
    assert r["schema"] == 1 and r["state"] == "chi"
    assert r["people"][0] == {"ocd_person": "ocd-person/a42", "name": "Ann Alder", "given": "Ann", "family": "Alder", "other_names": ["Alder, Ann"],
                              "party": "", "chamber": "legislature", "district": "42", "start": "2019-05-20"}
    assert m.display_name("Moreno, Proco Joe") == "Proco Joe Moreno" and m.display_name("Burnett, Jr., Walter") == "Walter Burnett Jr."
    assert m.round_coords([[1.123456789, 2.1], [3.0, 4.987654321]]) == [[1.12346, 2.1], [3.0, 4.98765]]


if __name__ == "__main__":
    test_convert()
    print("ok")
