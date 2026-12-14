#!/usr/bin/env python3
"""Offline tests for build_executive_roster.py. Writes a tiny fake openstates/people tree,
congress-legislators executive.json and extra file to a temp dir. No network.
Run: python3 scripts/test_build_executive_roster.py
"""
import json
import tempfile
import unittest
from pathlib import Path

import build_executive_roster as r

TODAY = "2026-12-13"


def _yml(root, rel, text):
    p = Path(root) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text, encoding="utf-8")


GOV = """id: ocd-person/g
name: Jay Governor
given_name: Jay
family_name: Governor
party:
- name: Democratic
roles:
- start_date: '2019-01-14'
  end_date: '2027-01-04'
  type: governor
  jurisdiction: ocd-jurisdiction/country:us/state:il/government
"""
GONE = """id: ocd-person/x
name: Old Officer
roles:
- end_date: '2025-06-30'
  type: attorney general
  jurisdiction: ocd-jurisdiction/country:us/state:il/government
"""
APPOINTED = """id: ocd-person/c
name: Casey Elections
roles:
- type: chief election officer
  jurisdiction: ocd-jurisdiction/country:us/state:il/government
"""
MAYOR = """id: ocd-person/m
name: Max Mayor
given_name: Max
family_name: Mayor
roles:
- start_date: '2023-05-15'
  end_date: '2027-05-16'
  type: mayor
  jurisdiction: ocd-jurisdiction/country:us/state:il/place:chicago/government
"""
TOWN = """id: ocd-person/t
name: Town Mayor
roles:
- type: mayor
  jurisdiction: ocd-jurisdiction/country:us/state:il/place:aurora/government
"""
EXTRA = """
- office: comptroller
  label: Comptroller
  place: il
  level: state
  name: Cara Comptroller
  given: Cara
  family: Comptroller
  party: Democratic
  end: "2027-01-10"
  source_url: https://comptroller.example.gov/
  source_note: >-
    The Comptroller's
    website
  checked: "2026-12-13"
- office: governor
  label: Governor
  place: il
  level: state
  name: Should Not Win
  end: "2027-01-10"
  source_url: https://gov.example.gov/
  source_note: x
  checked: "2026-12-13"
- office: treasurer
  label: Treasurer
  place: il
  level: state
  name: Past Term
  end: "2026-01-01"
  source_url: https://t.example.gov/
  source_note: x
  checked: "2025-12-01"
- office: city_clerk
  label: City Clerk
  place: il
  level: city
  city: chi
  name: Cleo Clerk
  given: Cleo
  family: Clerk
  end: "2027-05-16"
  source_url: https://clerk.example.gov/
  source_note: Clerk's website
  checked: "2026-12-13"
"""
EXECUTIVE = [
    {"id": {"bioguide": "V1"}, "name": {"first": "James", "nickname": "J.D.", "last": "Vance", "official_full": "J.D. Vance"},
     "terms": [{"type": "viceprez", "start": "2025-01-20", "end": "2029-01-20", "party": "Republican"}]},
    {"id": {}, "name": {"first": "Pat", "middle": "Q.", "last": "President"},
     "terms": [{"type": "prez", "start": "2017-01-20", "end": "2021-01-20", "party": "X"},
               {"type": "prez", "start": "2025-01-20", "end": "2029-01-20", "party": "Republican"}]},
    {"id": {}, "name": {"first": "Former", "last": "One"}, "terms": [{"type": "prez", "start": "2021-01-20", "end": "2025-01-20"}]},
]


class Build(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        self.people = root / "people"
        _yml(self.people, "data/il/executive/Jay-Governor.yml", GOV)
        _yml(self.people, "data/il/executive/Old-Officer.yml", GONE)
        _yml(self.people, "data/il/executive/Casey.yml", APPOINTED)
        _yml(self.people, "data/il/municipalities/Max-Mayor.yml", MAYOR)
        _yml(self.people, "data/il/municipalities/Town-Mayor.yml", TOWN)
        self.extra = root / "extra.yml"
        self.extra.write_text(EXTRA, encoding="utf-8")
        self.exe = root / "executive.json"
        self.exe.write_text(json.dumps(EXECUTIVE), encoding="utf-8")

    def tearDown(self):
        self.tmp.cleanup()

    def test_current_officials_each_with_a_source(self):
        out = r.build(self.people, self.exe, self.extra, TODAY)
        us = [(o["office"], o["name"]) for o in out["us"]]
        self.assertEqual(us, [("president", "Pat Q. President"), ("vice_president", "J.D. Vance")])
        self.assertEqual(out["us"][1]["bioguide"], "V1")
        il = [(o["office"], o["place"], o["name"]) for o in out["il"]]
        self.assertEqual(il, [("governor", "il", "Jay Governor"), ("comptroller", "il", "Cara Comptroller"),
                              ("mayor", "chi", "Max Mayor"), ("city_clerk", "chi", "Cleo Clerk")])
        for o in out["us"] + out["il"]:
            self.assertTrue(o["source_url"].startswith("https://"), o)
        gov = out["il"][0]
        self.assertEqual(gov["source_url"], r.OPEN_STATES + "data/il/executive/Jay-Governor.yml")
        self.assertEqual(gov["party"], "Democratic")
        self.assertEqual(out["il"][1]["source_note"], "The Comptroller's website")
        self.assertEqual(out["il"][1]["checked"], "2026-12-13")
        self.assertNotIn("checked", gov)

    def test_open_states_wins_over_a_checked_in_entry_and_ended_terms_drop(self):
        names = [o["name"] for o in r.build(self.people, self.exe, self.extra, TODAY)["il"]]
        self.assertNotIn("Should Not Win", names)
        self.assertNotIn("Past Term", names)
        self.assertNotIn("Old Officer", names)
        self.assertNotIn("Casey Elections", names, "appointed offices are left out")
        self.assertNotIn("Town Mayor", names, "only cities govbot has council data for")

    def test_write_is_stable_and_versioned(self):
        out = Path(self.tmp.name) / "out"
        rosters = r.build(self.people, self.exe, self.extra, TODAY)
        self.assertEqual(r.write(out, rosters, "2026-12-13T00:00:00Z"), 6)
        doc = json.loads((out / "il.json").read_text(encoding="utf-8"))
        self.assertEqual((doc["schema"], doc["state"]), (1, "il"))
        first = (out / "il.json").read_bytes()
        r.write(out, rosters, "2026-12-13T00:00:00Z")
        self.assertEqual(first, (out / "il.json").read_bytes())

    def test_nothing_found_writes_nothing(self):
        empty = Path(self.tmp.name) / "empty"
        (empty / "data").mkdir(parents=True)
        self.assertEqual(r.build(empty, None, None, TODAY), {})
        none = empty / "none.yml"
        none.write_text("[]\n", encoding="utf-8")
        self.assertEqual(r.main(["--people-dir", str(empty), "--extra", str(none), "--outdir", str(empty / "o")]), 1)
        self.assertFalse((empty / "o").exists())


class Due(unittest.TestCase):
    def test_an_ended_or_ending_entry_warns_in_the_run_summary_and_exits_nonzero(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _yml(root / "people", "data/il/executive/Jay-Governor.yml", GOV)
            extra = root / "extra.yml"
            extra.write_text(EXTRA, encoding="utf-8")
            lines = r.check_due(extra, "2026-11-01")
            self.assertEqual(len(lines), 1, lines)
            self.assertTrue(lines[0].startswith(f"::warning file={extra}::Past Term (Treasurer): the term ended 2026-01-01"), lines[0])
            soon = r.check_due(extra, "2026-12-20")
            self.assertTrue(any("Cara Comptroller (Comptroller): the term ends 2027-01-10" in x for x in soon), soon)
            out = root / "out"
            self.assertEqual(r.main(["--people-dir", str(root / "people"), "--extra", str(extra), "--outdir", str(out)]), 3)
            self.assertTrue((out / "il.json").exists(), "the current entries are still written")

    def test_the_next_term_checked_in_is_published_ahead_and_ends_the_warning(self):
        nxt = """- office: comptroller
  label: Comptroller
  place: il
  level: state
  name: Nell Next
  start: "2027-01-11"
  end: "2031-01-12"
  source_url: https://elections.example.gov/
  source_note: certified results
  checked: "2026-12-14"
"""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _yml(root / "people", "data/il/executive/Jay-Governor.yml", GOV)
            extra = root / "extra.yml"
            extra.write_text(EXTRA + nxt, encoding="utf-8")
            soon = r.check_due(extra, "2026-12-20")
            self.assertFalse(any("Cara Comptroller" in x for x in soon), soon)
            self.assertFalse(any("Nell Next" in x for x in soon), soon)
            comp = lambda day: [e["name"] for e in r.build(root / "people", None, extra, day)["il"] if e["office"] == "comptroller"]
            self.assertEqual(comp("2026-12-20"), ["Cara Comptroller", "Nell Next"], "both terms, in term order")
            self.assertEqual(comp("2027-01-11"), ["Nell Next"], "the ended term drops out")
            self.assertFalse(any("Cara" in x for x in r.check_due(extra, "2027-02-01")), "an ended term with its successor in needs no warning")


if __name__ == "__main__":
    unittest.main()
