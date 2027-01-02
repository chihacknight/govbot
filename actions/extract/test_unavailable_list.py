#!/usr/bin/env python3
"""Tests for utils/unavailable_list.py: .extraction_unavailable.json lists every bill still marked.

    cd actions/extract && python3 -m unittest test_unavailable_list
"""

import contextlib
import io
import json
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from utils import unavailable_list as U


class UnavailableList(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name)

    def tearDown(self):
        self._tmp.cleanup()

    def bill(self, bill, mark=None, session="24", good=None):
        d = self.repo / "country:us" / "state:mp" / "sessions" / session / "bills" / bill
        d.mkdir(parents=True, exist_ok=True)
        proc = {"logs_latest_update": "2026-12-01T00:00:00Z"}
        if mark:
            proc[U.MARK] = mark
        if good:
            proc[U.GOOD] = good
        (d / "metadata.json").write_text(json.dumps({"identifier": bill, "_processing": proc}, indent=2))

    def listed(self):
        path = self.repo / U.FILE
        return json.loads(path.read_text()) if path.exists() else None

    def test_a_bill_marked_on_an_earlier_run_stays_listed(self):
        # mp-24: SR24-07 is still marked in its metadata.json, but dropped off the list when a later run found others
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z"})
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        self.bill("HB24-2")
        self.assertEqual(U.write(self.repo), (2, False))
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
        self.assertEqual(U.write(self.repo), (1, True))
        self.assertEqual([e["bill_id"] for e in self.listed()], ["HB24-1"])

    def test_rewriting_the_list_leaves_no_temporary_file(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        U.write(self.repo)
        self.bill("HB24-2", {"reason": "dead_link", "checked_at": "2026-12-31T02:00:00Z"})
        self.assertEqual(U.write(self.repo), (2, True))
        self.assertEqual(sorted(p.name for p in self.repo.iterdir()), sorted(["country:us", U.FILE]))

    def test_a_write_that_fails_keeps_the_old_list_and_leaves_no_temporary_file(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        U.write(self.repo)
        before = (self.repo / U.FILE).read_bytes()
        self.bill("HB24-2", {"reason": "dead_link", "checked_at": "2026-12-31T02:00:00Z"})
        with mock.patch.object(U.os, "replace", side_effect=OSError(28, "No space left on device")):
            with self.assertRaises(OSError):
                U.write(self.repo)
        self.assertEqual((self.repo / U.FILE).read_bytes(), before)
        self.assertEqual(sorted(p.name for p in self.repo.iterdir()), sorted(["country:us", U.FILE]))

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
        self.assertEqual(U.write(self.repo), (0, True))
        self.assertIsNone(self.listed())
        self.assertEqual(U.write(self.repo), (0, False))  # and no file is made when there was none

    def test_a_bill_that_only_names_the_mark_elsewhere_isnt_listed(self):
        d = self.repo / "country:us" / "state:mp" / "sessions" / "24" / "bills" / "HB24-3"
        d.mkdir(parents=True)
        (d / "metadata.json").write_text(json.dumps({"title": f"about {U.MARK}", "_processing": {}}))
        self.assertEqual(U.write(self.repo), (0, False))

    def test_a_mark_older_than_the_last_good_extraction_isnt_listed(self):
        # The old layout never drops the mark: a later run that got text only stamps text_extraction_latest_update
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00.123456Z"},
                  good="2026-12-28T02:00:00.5Z")
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"},
                  good="2026-12-28T02:00:00Z")  # marked after the good run: current
        self.bill("HB24-2", {"reason": "dead_link"}, good="2026-12-28T02:00:00Z")  # no checked_at: stale
        self.bill("HB24-3", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"}, good="not a time")
        self.assertEqual(U.write(self.repo), (2, False))
        self.assertEqual([e["bill_id"] for e in self.listed()], ["HB24-1", "HB24-3"])

    def test_stamps_with_an_offset_compare_with_z_stamps(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00+00:00"},
                  good="2026-12-28T02:00:00Z")  # marked after the good run: current
        self.bill("HB24-2", {"reason": "dead_link", "checked_at": "2026-12-27T20:00:00-06:00"},
                  good="2026-12-28T02:00:00Z")  # 02:00Z: the same moment, not later: current
        self.bill("HB24-3", {"reason": "dead_link", "checked_at": "2026-12-27T19:00:00-06:00"},
                  good="2026-12-28T02:00:00Z")  # an hour before the good run: stale
        self.assertEqual(U.write(self.repo), (2, False))
        self.assertEqual([e["bill_id"] for e in self.listed()], ["HB24-1", "HB24-2"])

    def test_a_stamp_that_isnt_a_string_doesnt_stop_the_rebuild(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": 5})  # hand-edited data
        self.bill("HB24-2", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"}, good=["2027-01-01"])
        self.bill("HB24-3", {"reason": "dead_link", "checked_at": 5}, good="2026-12-28T02:00:00Z")
        self.assertEqual(U.write(self.repo), (2, False))  # no good stamp to go by: still listed; with one: stale
        self.assertEqual([e["bill_id"] for e in self.listed()], ["HB24-1", "HB24-2"])

    def test_a_file_it_cant_read_is_skipped_with_a_warning_and_the_rest_listed(self):
        self.bill("HB24-1", {"reason": "dead_link", "checked_at": "2026-12-31T01:00:00Z"})
        bills = self.repo / "country:us" / "state:mp" / "sessions" / "24" / "bills"
        for name, text in [("HB24-4", '{"_processing": {"%s": ' % U.MARK),  # cut off
                           ("HB24-5", json.dumps([U.MARK])),  # not an object
                           ("HB24-6", json.dumps({"_processing": [U.MARK]})),
                           ("HB24-7", json.dumps({"_processing": {U.MARK: "dead_link"}}))]:
            (bills / name).mkdir()
            (bills / name / "metadata.json").write_text(text)
        (bills / "HB24-8" / "metadata.json").mkdir(parents=True)  # read_bytes fails: an OSError
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(U.write(self.repo), (1, False))
        warned = [l for l in out.getvalue().splitlines() if l.startswith("::warning::")]
        self.assertEqual(sorted(l.split("/bills/")[1].split("/")[0] for l in warned), ["HB24-4", "HB24-7", "HB24-8"])

    def test_the_command_line_says_whether_there_was_a_file(self):
        def run():
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(U.main([str(self.repo)]), 0)
            return out.getvalue().strip()
        self.assertEqual(run(), f"📝 {U.FILE}: 0 bills still marked unavailable (no file)")
        self.bill("SR24-07", {"reason": "no_text_layer", "checked_at": "2026-12-20T01:00:00Z"})
        self.assertEqual(run(), f"📝 {U.FILE}: 1 bills still marked unavailable")
        self.bill("SR24-07")
        self.assertEqual(run(), f"📝 {U.FILE}: 0 bills still marked unavailable (file removed)")


if __name__ == "__main__":
    unittest.main()
