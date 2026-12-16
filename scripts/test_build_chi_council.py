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
    # When they took the seat: one stay over back-to-back terms; a gap in DataMade's rows is not a date.
    assert m.seated_since([("2023-05-15", "2027-05-16")], "2023-05-15") == "2023-05-15"
    assert m.seated_since([("2019-05-20", "2023-05-14"), ("2023-05-15", "2027-05-16")], "2023-05-15") == "2019-05-20", "re-elected: seated since the first term"
    assert m.seated_since([("2007-05-21", "2019-05-28"), ("2022-01-10", "2027-05-16")], "2022-01-10") == "", "Reilly: rows missing 2019-2022, so not known"
    assert m.seated_since([("2011-05-16", "2015-05-17"), ("2022-02-07", "2027-05-16")], "2022-02-07") == "", "Sposato, the same"
    assert m.seated_since([], "") == ""
    with tempfile.TemporaryDirectory() as t3:  # the roster's start goes through seated_since, from the real rows
        db3 = Path(t3) / "c.db"
        c3 = sqlite3.connect(db3)
        c3.executescript(SCHEMA)
        for w in range(1, 51):
            c3.execute("insert into post values (?,?,'Alderman','d')", (f"w{w}", f"Ward {w}"))
            c3.execute("insert into person values (?,?,'')", (f"p{w}", f"Alder{w}, Ann"))
            c3.execute("insert into membership values (?,?,?,'2023-05-15','2027-05-16')", (f"m{w}", f"p{w}", f"w{w}"))
        c3.execute("insert into membership values ('old42','p42','w42','2007-05-21','2019-05-28')")
        c3.execute("insert into membership values ('old11','p11','w11','2019-05-20','2023-05-14')")
        c3.commit()
        c3.close()
        alders = {a["ward"]: a for a in m.current_alders(db3, "2026-12-14")}
        assert alders[1]["term_start"] == "2023-05-15" and alders[11]["term_start"] == "2019-05-20" and alders[42]["term_start"] == ""
        assert m.roster_json([alders[42]], "t")["people"][0]["start"] == ""
    assert m.folder_name("SO2026 -0001/x") == "SO2026-0001x"
    assert m.split_name("Moreno, Proco Joe") == ("Proco Joe", "Moreno") and m.split_name("Burnett, Jr., Walter") == ("Walter", "Burnett Jr.")
    r = m.roster_json([{"ward": 42, "name": "Ann Alder", "sort_name": "Alder, Ann", "ocd_id": "ocd-person/a42", "term_start": "2019-05-20", "term_end": "2027-05-16"}], "t")
    assert r["schema"] == 1 and r["state"] == "chi"
    assert r["people"][0] == {"ocd_person": "ocd-person/a42", "name": "Ann Alder", "given": "Ann", "family": "Alder", "other_names": ["Alder, Ann"],
                              "party": "", "chamber": "legislature", "district": "42", "start": "2019-05-20", "end": "2027-05-16"}
    assert m.display_name("Moreno, Proco Joe") == "Proco Joe Moreno" and m.display_name("Burnett, Jr., Walter") == "Walter Burnett Jr."
    assert m.round_coords([[1.123456789, 2.1], [3.0, 4.987654321]]) == [[1.12346, 2.1], [3.0, 4.98765]]



def test_a_new_council_datamade_has_not_recorded_keeps_the_last_roster_and_warns(monkeypatch, tmp_path):
    """2027-05-17: every 2023-2027 term has ended. A ward DataMade hasn't caught up on keeps its last
    alderperson (as the last roster had), the build goes on, and the job summary says so."""
    db = tmp_path / "c.db"
    c = sqlite3.connect(db)
    c.executescript(SCHEMA)
    for w in range(1, 51):
        c.execute("insert into post values (?,?,'Alderman','d')", (f"w{w}", f"Ward {w}"))
        c.execute("insert into person values (?,?,'')", (f"p{w}", f"Alder{w}, Ann"))
        c.execute("insert into membership values (?,?,?,'2023-05-15','2027-05-16')", (f"m{w}", f"p{w}", f"w{w}"))
    c.execute("insert into person values ('old7','Older, Otto','')")
    c.execute("insert into membership values ('o7','old7','w7','2019-05-20','2023-05-14')")
    # DataMade has the new council's member for ward 7 only.
    c.execute("insert into person values ('new7','Newer, Nia','')")
    c.execute("insert into membership values ('n7','new7','w7','2027-05-17','2031-05-18')")
    c.commit()
    c.close()
    assert not any(a["held_over"] for a in m.current_alders(db, "2027-05-16")), "the last day of the term: all current"
    alders = {a["ward"]: a for a in m.current_alders(db, "2027-05-17")}
    assert len(alders) == 50
    assert alders[7]["name"] == "Nia Newer" and not alders[7]["held_over"], "a recorded new term wins"
    assert alders[8]["name"] == "Ann Alder8" and alders[8]["held_over"] and alders[8]["term_end"] == "2027-05-16", "the last term, not an older one"
    summary = tmp_path / "summary.md"
    monkeypatch.setenv("GITHUB_ACTIONS", "true")
    monkeypatch.setenv("GITHUB_STEP_SUMMARY", str(summary))
    m.warn_held_over(list(alders.values()), "2027-05-17")
    text = summary.read_text()
    assert "49 ward(s) have no current alderperson" in text and "- Ward 8: Ann Alder8, term ended 2027-05-16" in text and "Ward 7:" not in text
    r = m.roster_json([alders[8]], "t")["people"][0]
    assert r["end"] == "2027-05-16" and "held_over" not in r, "readers see the ended term by its end date"


if __name__ == "__main__":
    test_convert()
    print("ok")
