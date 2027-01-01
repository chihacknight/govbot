#!/usr/bin/env python3
"""Tests for utils/unavailable_list.py: .extraction_unavailable.json lists every bill still marked.

    cd actions/extract && python3 -m unittest test_unavailable_list
"""

import json
import tempfile
import unittest
from pathlib import Path

from utils import unavailable_list as U


class UnavailableList(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name)

    def tearDown(self):
        self._tmp.cleanup()

    def bill(self, bill, mark=None, session="24"):
        d = self.repo / "country:us" / "state:mp" / "sessions" / session / "bills" / bill
        d.mkdir(parents=True, exist_ok=True)
        proc = {"logs_latest_update": "2026-12-01T00:00:00Z"}
        if mark:
            proc[U.MARK] = mark
        (d / "metadata.json").write_text(json.dumps({"identifier": bill, "_processing": proc}, indent=2))

    def listed(self):
        path = self.repo / U.FILE
        return json.loads(path.read_text()) if path.exists() else None

    def test_a_bill_marked_on_an_earlier_run_stays_listed(self):
        # mp-24: SR24-07 is still marked in its metadata.json, but dropped off the list when a later run found others
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z"})
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        self.bill("HB24-2")
        self.assertEqual(U.write(self.repo), 2)
        self.assertEqual(self.listed(), [
            {"bill_id": "HB24-1", "reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z",
             "metadata_file": "country:us/state:mp/sessions/24/bills/HB24-1/metadata.json"},
            {"bill_id": "SR24-07", "reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z",
             "metadata_file": "country:us/state:mp/sessions/24/bills/SR24-07/metadata.json"},
        ])

    def test_a_bill_whose_text_arrives_drops_off(self):
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z"})
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        U.write(self.repo)
        self.bill("SR24-07")  # text arrived: extract cleared the mark
        self.assertEqual(U.write(self.repo), 1)
        self.assertEqual([e["bill_id"] for e in self.listed()], ["HB24-1"])

    def test_paths_are_relative_to_the_repo(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        U.write(self.repo)
        path = self.listed()[0]["metadata_file"]
        self.assertFalse(path.startswith("/"))
        self.assertTrue((self.repo / path).is_file())

    def test_a_run_with_no_change_writes_the_same_bytes_and_leaves_the_file_alone(self):
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z", "from_logs_update": ""})
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"}, session="23")
        U.write(self.repo)
        path = self.repo / U.FILE
        before, mtime = path.read_bytes(), path.stat().st_mtime_ns
        U.write(self.repo)
        self.assertEqual(path.read_bytes(), before)
        self.assertEqual(path.stat().st_mtime_ns, mtime)  # not rewritten at all

    def test_no_marks_removes_the_file(self):
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z"})
        U.write(self.repo)
        self.bill("SR24-07")
        self.assertEqual(U.write(self.repo), 0)
        self.assertIsNone(self.listed())
        self.assertEqual(U.write(self.repo), 0)  # and no file is made when there was none

    def test_a_bill_that_only_names_the_mark_elsewhere_isnt_listed(self):
        d = self.repo / "country:us" / "state:mp" / "sessions" / "24" / "bills" / "HB24-3"
        d.mkdir(parents=True)
        (d / "metadata.json").write_text(json.dumps({"title": f"about {U.MARK}", "_processing": {}}))
        self.assertEqual(U.write(self.repo), 0)


if __name__ == "__main__":
    unittest.main()
