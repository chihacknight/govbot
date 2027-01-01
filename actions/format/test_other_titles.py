#!/usr/bin/env python3
"""Offline tests for other_titles order: sorted for usa and ca (their scrapers build the list from a set(), so the
order is random), kept as scraped everywhere else, oh above all (one title per version, in version order).

    cd actions/format && python3 test_other_titles.py

Each test runs whole nights through load_json_files + process_and_save, the path main.py takes.
"""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

from handlers.bill import SORTED_OTHER_TITLES
from utils.io_utils import load_json_files
from utils.process_utils import process_and_save
from utils.timestamp_tracker import read_latest_timestamps

NIGHTS = [f"2026-12-0{n}T10:00:00+00:00" for n in range(1, 10)]
TITLES = [{"note": "", "title": "Zebra Act"}, {"note": "", "title": "An Act about apples"}, {"note": "", "title": "Middle title"}]


def bill(titles, identifier="HB1", **fields):
    data = {
        "legislative_session": "S1",
        "identifier": identifier,
        "title": f"A bill {identifier}",
        "other_titles": titles,
        "actions": [{"description": "Introduced", "date": "2026-01-14", "organization_id": "x", "classification": []}],
        "sponsorships": [],
        "versions": [],
        "sources": [{"url": f"https://x/{identifier}"}],
    }
    data.update(fields)
    return data


class OtherTitles(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.repo = self.root / "repo"
        self.errors = self.repo / ".windycivi" / "errors"
        self.errors.mkdir(parents=True)
        self.night_no = 0

    def tearDown(self):
        self._tmp.cleanup()

    def night(self, st, *bills):
        first_seen = NIGHTS[self.night_no]
        self.night_no += 1
        scrape = self.root / f"scrape{self.night_no}"
        scrape.mkdir()
        for n, b in enumerate(bills):
            (scrape / f"bill_{n}.json").write_text(json.dumps(b))
        with contextlib.redirect_stdout(io.StringIO()):
            ts = read_latest_timestamps(self.repo)
            files = load_json_files(scrape, self.errors / "event_archive", self.errors, ts)
            process_and_save(st, files, self.errors, {"S1": {"name": "S1", "date_folder": "S1"}},
                             self.repo / ".windycivi" / "new_sessions_added.txt", self.repo, ts, self.repo,
                             first_seen=first_seen)

    def meta(self, st, identifier="HB1"):
        path = self.repo / "country:us" / f"state:{st}" / "sessions" / "S1" / "bills" / identifier / "metadata.json"
        return json.loads(path.read_text())

    def snapshot(self):
        return {str(p.relative_to(self.repo)): p.read_bytes() for p in sorted(self.repo.rglob("*")) if p.is_file()
                if p.name != "latest_timestamp_seen.txt"}

    def check_sorted_and_steady(self, st):
        self.night(st, bill(TITLES))
        got = [t["title"] for t in self.meta(st)["other_titles"]]
        self.assertEqual(got, ["An Act about apples", "Middle title", "Zebra Act"])
        stamp = self.meta(st)["_processing"].get("content_latest_update")
        before = self.snapshot()
        self.night(st, bill(list(reversed(TITLES))))  # upstream's set() gives a new order
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(self.meta(st)["_processing"].get("content_latest_update"), stamp)

    def test_usa_is_sorted_and_a_reorder_changes_no_file(self):
        self.check_sorted_and_steady("usa")

    def test_ca_is_sorted_and_a_reorder_changes_no_file(self):
        self.check_sorted_and_steady("ca")

    def test_a_new_title_is_sorted_in(self):
        self.night("usa", bill(TITLES))
        self.night("usa", bill(TITLES + [{"note": "", "title": "Beta title"}]))
        self.assertEqual([t["title"] for t in self.meta("usa")["other_titles"]],
                         ["An Act about apples", "Beta title", "Middle title", "Zebra Act"])

    def test_a_kept_list_is_sorted_too(self):
        """usa HR1008: tonight's scrape has no other_titles, so the guard keeps metadata.json's, which an older
        run wrote unsorted. It is sorted as it is written, once, and then stays."""
        self.night("wy", bill(TITLES))  # an unsorted metadata.json, as before this change
        old = self.repo / "country:us" / "state:wy"
        new = self.repo / "country:us" / "state:usa"
        old.rename(new)
        self.night("usa", bill([]))
        self.assertEqual([t["title"] for t in self.meta("usa")["other_titles"]],
                         ["An Act about apples", "Middle title", "Zebra Act"])
        before = self.snapshot()
        self.night("usa", bill([]))
        self.assertEqual(self.snapshot(), before)

    def test_oh_keeps_its_order(self):
        """oh's other_titles are one long title per version, in version order: position is the only link to the
        version. This guards against someone adding oh to SORTED_OTHER_TITLES."""
        self.assertNotIn("oh", SORTED_OTHER_TITLES)
        per_version = [{"note": "long title", "title": "To amend sections 3314.03 and 3326.11"},
                       {"note": "long title", "title": "To amend sections 3314.03 and 3326.11"},
                       {"note": "long title", "title": "To amend sections 909.07 and 921.01"},
                       {"note": "long title", "title": "An earlier-sorting title, last version"}]
        self.night("oh", bill(per_version))
        self.assertEqual(self.meta("oh")["other_titles"], per_version)

    def test_other_jurisdictions_keep_the_scraped_order(self):
        self.night("wy", bill(TITLES))
        self.assertEqual(self.meta("wy")["other_titles"], TITLES)


if __name__ == "__main__":
    unittest.main()
