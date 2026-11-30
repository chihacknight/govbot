#!/usr/bin/env python3
"""Offline tests for build_people_roster.py (party + seat enrichment).

Writes a tiny fake openstates/people tree to a temp dir and checks the roster
shape. No network. Run: python3 scripts/test_build_people_roster.py
"""
import json
import tempfile
import unittest
from pathlib import Path

import build_people_roster as r


def _write(dirpath, state, fname, text):
    leg = Path(dirpath) / "data" / state / "legislature"
    leg.mkdir(parents=True, exist_ok=True)
    (leg / fname).write_text(text, encoding="utf-8")


class AreaLabel(unittest.TestCase):
    def test_numeric_district(self):
        self.assertEqual(r._area({"type": "upper", "district": "5"}), "Senate District 5")
        self.assertEqual(r._area({"type": "lower", "district": "19"}), "House District 19")

    def test_alnum_district(self):
        self.assertEqual(r._area({"type": "lower", "district": "4B"}), "House District 4B")

    def test_named_district_kept_verbatim(self):
        self.assertEqual(r._area({"type": "lower", "district": "3rd Middlesex"}),
                         "House · 3rd Middlesex")

    def test_no_chamber_word_for_legislature(self):
        self.assertEqual(r._area({"type": "legislature", "district": "7"}), "District 7")

    def test_missing_district(self):
        self.assertEqual(r._area({"type": "upper", "district": ""}), "Senate")

    def test_none(self):
        self.assertEqual(r._area(None), "")


class Current(unittest.TestCase):
    def test_prefers_active_role(self):
        rows = [{"district": "1", "start_date": "2019", "end_date": "2021"},
                {"district": "9", "start_date": "2021"}]
        self.assertEqual(r._current(rows)["district"], "9")

    def test_latest_when_all_ended(self):
        rows = [{"district": "1", "start_date": "2015", "end_date": "2017"},
                {"district": "3", "start_date": "2019", "end_date": "2021"}]
        self.assertEqual(r._current(rows)["district"], "3")


class Roster(unittest.TestCase):
    def test_emits_party_and_area(self):
        with tempfile.TemporaryDirectory() as d:
            _write(d, "ak", "hall.yml",
                   "name: Carolyn Hall\n"
                   "given_name: Carolyn\n"
                   "family_name: Hall\n"
                   "party:\n  - name: Democratic\n"
                   "roles:\n  - type: lower\n    district: '19'\n")
            # A prior party role that ended must not win over the active one.
            _write(d, "ak", "smith.yml",
                   "name: Bob Smith\n"
                   "given_name: Bob\n"
                   "family_name: Smith\n"
                   "party:\n"
                   "  - name: Republican\n    end_date: '2020-01-01'\n"
                   "  - name: Independent\n"
                   "roles:\n"
                   "  - type: upper\n    district: '3'\n    end_date: '2019'\n"
                   "  - type: upper\n    district: '7'\n")
            roster, count = r.build_roster(d)
        self.assertEqual(count, 2)
        self.assertEqual(roster["ak"]["hall"], [["Carolyn", "Carolyn Hall",
                                                 "Democratic", "House District 19"]])
        self.assertEqual(roster["ak"]["smith"], [["Bob", "Bob Smith",
                                                  "Independent", "Senate District 7"]])

    def test_missing_party_and_role_degrade_to_empty(self):
        with tempfile.TemporaryDirectory() as d:
            _write(d, "wy", "doe.yml",
                   "name: Jane Doe\ngiven_name: Jane\nfamily_name: Doe\n")
            roster, _ = r.build_roster(d)
        self.assertEqual(roster["wy"]["doe"], [["Jane", "Jane Doe", "", ""]])

    def test_skips_nameless(self):
        with tempfile.TemporaryDirectory() as d:
            _write(d, "ak", "bad.yml", "given_name: NoFamily\n")
            roster, count = r.build_roster(d)
        self.assertEqual(roster, {})
        self.assertEqual(count, 0)

    def test_congress_is_usa_with_federal_seats(self):
        with tempfile.TemporaryDirectory() as d:
            _write(d, "us", "rep.yml",
                   "name: Nydia Velazquez\ngiven_name: Nydia\nfamily_name: Velazquez\n"
                   "party:\n- name: Democratic\nroles:\n"
                   "- {type: lower, district: NY-12, start_date: 2011-01-05, end_date: 2013-01-03}\n"
                   "- {type: lower, district: NY-7, start_date: 2025-01-03, end_date: 2027-01-03}\n")
            _write(d, "us", "al.yml",
                   "name: Julie Fedorchak\ngiven_name: Julie\nfamily_name: Fedorchak\n"
                   "party:\n- name: Republican\nroles:\n- {type: lower, district: ND-AL, start_date: 2025-01-03}\n")
            _write(d, "us", "sen.yml",
                   "name: Todd Young\ngiven_name: Todd\nfamily_name: Young\n"
                   "party:\n- name: Republican\nroles:\n- {type: upper, district: Indiana, start_date: 2023-01-03}\n")
            roster, count = r.build_roster(d)
        self.assertNotIn("us", roster)
        self.assertEqual(count, 3)
        self.assertEqual(roster["usa"]["velazquez"], [["Nydia", "Nydia Velazquez", "Democratic", "U.S. House · NY-7"]])
        self.assertEqual(roster["usa"]["fedorchak"][0][3], "U.S. House · ND at-large")
        self.assertEqual(roster["usa"]["young"][0][3], "U.S. Senate · Indiana")


class ByDistrict(unittest.TestCase):
    TODAY = "2026-11-29"

    def _tree(self, d):
        _write(d, "wy", "a.yml",
               "id: ocd-person/aaa\nname: Ann Love\ngiven_name: Ann\nfamily_name: Love\n"
               "other_names:\n- name: Annie Love\n"
               "party:\n- name: Republican\nroles:\n"
               "- type: lower\n  district: '62A'\n  start_date: '2025-01-01'\n")
        _write(d, "wy", "b.yml",
               "id: ocd-person/bbb\nname: Bob Love\ngiven_name: Bob\nfamily_name: Love\n"
               "party:\n- name: Democratic\nroles:\n"
               "- type: lower\n  district: '62A'\n  start_date: '2025-01-01'\n")
        _write(d, "wy", "c.yml",
               "id: ocd-person/ccc\nname: Cy Old\ngiven_name: Cy\nfamily_name: Old\n"
               "roles:\n- type: upper\n  district: '3'\n  start_date: '2017-01-01'\n"
               "  end_date: '2021-01-01'\n")
        _write(d, "wy", "d.yml",
               "id: ocd-person/ddd\nname: Di Senator\ngiven_name: Di\nfamily_name: Senator\n"
               "roles:\n- type: upper\n  district: '10'\n  start_date: '2023-01-01'\n"
               "  end_date: '2027-01-04'\n")
        _write(d, "wy", "e.yml",
               "id: ocd-person/eee\nname: Ed Second\ngiven_name: Ed\nfamily_name: Second\n"
               "roles:\n- type: lower\n  district: '9'\n  start_date: '2025-01-01'\n")
        _write(d, "us", "f.yml",
               "id: ocd-person/fff\nname: Fay Rep\ngiven_name: Fay\nfamily_name: Rep\n"
               "party:\n- name: Republican\nother_identifiers:\n"
               "- scheme: bioguide\n  identifier: R000001\nroles:\n"
               "- type: lower\n  district: FL-4\n  start_date: '2025-01-03'\n")
        _write(d, "us", "g.yml",
               "id: ocd-person/ggg\nname: Gus Atlarge\ngiven_name: Gus\nfamily_name: Atlarge\n"
               "roles:\n- type: lower\n  district: ND-AL\n  start_date: '2025-01-03'\n")
        _write(d, "us", "h.yml",
               "id: ocd-person/hhh\nname: Hal Senator\ngiven_name: Hal\nfamily_name: Senator\n"
               "other_identifiers:\n- scheme: bioguide\n  identifier: S000002\nroles:\n"
               "- type: upper\n  district: Indiana\n  start_date: '2023-01-03'\n")

    def test_current_roles_only_and_shape(self):
        with tempfile.TemporaryDirectory() as d:
            self._tree(d)
            wy = r.build_by_district(d, today=self.TODAY)["wy"]
            ids = {p["ocd_person"] for p in wy}
            self.assertNotIn("ocd-person/ccc", ids)   # ended role skipped
            self.assertIn("ocd-person/ddd", ids)      # future end_date is still current
            ann = next(p for p in wy if p["ocd_person"] == "ocd-person/aaa")
            self.assertEqual(ann["district"], "62A")
            self.assertEqual(ann["chamber"], "lower")
            self.assertEqual(ann["other_names"], ["Annie Love"])
            self.assertEqual(ann["party"], "Republican")
            self.assertNotIn("bioguide", ann)

    def test_multi_member_district_and_sort(self):
        with tempfile.TemporaryDirectory() as d:
            self._tree(d)
            wy = r.build_by_district(d, today=self.TODAY)["wy"]
            lower = [(p["district"], p["family"]) for p in wy if p["chamber"] == "lower"]
            self.assertEqual(lower, [("9", "Second"), ("62A", "Love"), ("62A", "Love")])
            self.assertEqual([p["given"] for p in wy if p["district"] == "62A"], ["Ann", "Bob"])

    def test_congress(self):
        with tempfile.TemporaryDirectory() as d:
            self._tree(d)
            us = {p["ocd_person"]: p for p in r.build_by_district(d, today=self.TODAY)["us"]}
            fay, gus, hal = us["ocd-person/fff"], us["ocd-person/ggg"], us["ocd-person/hhh"]
            self.assertEqual((fay["state"], fay["district"], fay["bioguide"]), ("fl", "4", "R000001"))
            self.assertEqual((gus["state"], gus["district"]), ("nd", "at-large"))
            self.assertEqual((hal["state"], hal["district"], hal["chamber"]), ("in", None, "upper"))

    def test_write_is_deterministic(self):
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryDirectory() as o1, \
                tempfile.TemporaryDirectory() as o2:
            self._tree(d)
            args = dict(generated_at="2026-11-29T00:00:00Z", today=self.TODAY)
            r.write_by_district(d, o1, **args)
            r.write_by_district(d, o2, **args)
            self.assertEqual((Path(o1) / "wy.json").read_bytes(), (Path(o2) / "wy.json").read_bytes())
            doc = json.loads((Path(o1) / "us.json").read_text())
            self.assertEqual((doc["schema"], doc["state"]), (1, "us"))

    def test_cli_adds_roster_next_to_people_json(self):
        with tempfile.TemporaryDirectory() as d, tempfile.TemporaryDirectory() as o:
            self._tree(d)
            rc = r.main(["--people-dir", d, "--output", str(Path(o) / "people.json"),
                         "--by-district", str(Path(o) / "roster")])
            self.assertEqual(rc, 0)
            self.assertTrue((Path(o) / "people.json").exists())
            self.assertTrue((Path(o) / "roster" / "wy.json").exists())


if __name__ == "__main__":
    unittest.main(verbosity=2)
