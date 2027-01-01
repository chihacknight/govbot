#!/usr/bin/env python3
"""Offline tests for events: linked to their bill's session, one file per event, the same
files every night, and a failure that is counted and recorded, never silent.

    cd actions/format && python3 test_events.py

Each test runs whole nights through load_json_files + process_and_save +
link_events_to_bills_pipeline, the path main.py takes.
"""

import contextlib
import io
import json
import tempfile
import unittest
from unittest import mock
from pathlib import Path

from postprocessors.event_bill_linker import link_events_to_bills_pipeline
try:
    import jsonschema  # CI installs it (validate-snapshots.yml); the Pipfile doesn't
except ImportError:
    jsonschema = None
from utils.io_utils import load_json_files
from utils.process_utils import process_and_save
from utils.timestamp_tracker import read_latest_timestamps

SESSIONS = {"119": {"name": "119th Congress", "date_folder": "2025-2027"}}
SCHEMA = json.loads((Path(__file__).parent / "schemas" / "event.schema.json").read_text())


def bill(identifier):
    return {
        "legislative_session": "119",
        "identifier": identifier,
        "title": f"A bill {identifier}",
        "actions": [{"description": "Introduced", "date": "2025-01-14", "organization_id": "x", "classification": []}],
        "sponsorships": [],
        "versions": [],
        "sources": [{"url": f"https://x/{identifier}"}],
    }


def event(bill_name, committee="Committee on Energy and Natural Resources", date="2025-12-02T05:00:00+00:00"):
    # usa's shape (a real usa-119 file, shortened): no legislative_session, the bill named in the agenda, and
    # a name longer than the 40 characters the file name keeps.
    related = [{"name": bill_name, "entity_type": "bill", "note": "consideration",
                "bill_id": "~" + json.dumps({"identifier": bill_name})}] if bill_name else []
    return {
        "name": f"{committee} Hearings Held - {bill_name} - {committee}",
        "all_day": False, "start_date": date, "end_date": "", "status": "confirmed", "classification": "event",
        "description": "", "upstream_id": "", "location": {"name": "Washington, DC 20004", "note": "", "coordinates": None},
        "media": [], "documents": [], "links": [],
        "participants": [{"name": committee, "entity_type": "organization", "note": "participant",
                          "organization_id": "~" + json.dumps({"name": committee})}],
        "agenda": [{"description": "Associated Bills", "classification": [], "related_entities": related,
                    "subjects": [], "media": [], "notes": [], "order": 0, "extras": {}}],
        "sources": [{"url": "https://example.org", "note": ""}],
        "extras": {},
        "jurisdiction": {"id": "ocd-jurisdiction/country:us/government", "name": "United States",
                         "classification": "country", "division_id": "ocd-division/country:us"},
    }


class Events(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.repo = self.root / "repo"
        self.windycivi = self.repo / ".windycivi"
        self.errors = self.windycivi / "errors"
        self.errors.mkdir(parents=True)
        (self.windycivi / "sessions.json").write_text(json.dumps(SESSIONS))
        self.night_no = 0

    def tearDown(self):
        self._tmp.cleanup()

    def night(self, bills, events):
        self.night_no += 1
        scrape = self.root / f"scrape{self.night_no}"
        scrape.mkdir()
        for n, b in enumerate(bills):
            (scrape / f"bill_{n}.json").write_text(json.dumps(b))
        # The scraper names each event file by a new uuid every night.
        for n, e in enumerate(events):
            (scrape / f"event_{self.night_no}-{n}.json").write_text(json.dumps(e))
        with contextlib.redirect_stdout(io.StringIO()):
            ts = read_latest_timestamps(self.repo)
            files = load_json_files(scrape, self.errors / "event_archive", self.errors, ts)
            process_and_save("usa", files, self.errors, SESSIONS, self.windycivi / "new_sessions_added.txt",
                             self.repo, ts, self.repo, first_seen=f"2026-12-0{self.night_no}T10:00:00+00:00")
            return link_events_to_bills_pipeline(
                "usa", self.errors / "event_archive", self.repo, self.errors,
                self.windycivi / "bill_session_mapping.json", self.windycivi / "sessions.json")

    def events_dir(self):
        return self.repo / "country:us" / "state:usa" / "sessions" / "119" / "events"

    def snapshot(self):
        return {str(p.relative_to(self.repo)): p.read_bytes() for p in sorted(self.repo.rglob("*")) if p.is_file()}

    def test_every_event_is_saved_even_when_names_share_40_characters(self):
        ids = ["HR 1", "HR 2", "S 3"]
        stats = self.night([bill(i.replace(" ", "")) for i in ids], [event(i) for i in ids])
        self.assertEqual(stats, {"linked": 3, "failed": 0, "no_bill_found": 0, "no_bill_reference": 0})
        saved = sorted(self.events_dir().glob("*.json"))
        self.assertEqual(len(saved), 3)
        self.assertEqual({json.loads(p.read_text())["name"] for p in saved}, {event(i)["name"] for i in ids})
        self.assertTrue(all(p.name.startswith("20251202T050000Z_committee_on_energy_and_natural_resource_") for p in saved))
        self.assertFalse((self.errors / "event_failed").exists())
        self.assertFalse(list((self.errors / "event_archive").glob("*.json")))
        self.assertFalse(list(self.errors.glob("missing_session/*.json")))

    def test_an_unchanged_night_changes_no_file(self):
        night = ([bill("HR1"), bill("HR2")], [event("HR 1"), event("HR 2")])
        self.night(*night)
        before = self.snapshot()
        self.night(*night)
        self.assertEqual(self.snapshot(), before)

    def test_an_event_whose_bill_isnt_here_waits_in_the_archive(self):
        stats = self.night([bill("HR1")], [event("HR 1"), event("HR 99")])
        self.assertEqual((stats["linked"], stats["no_bill_found"]), (1, 1))
        self.assertEqual(len(list((self.errors / "event_archive").glob("*.json"))), 1)

    def test_a_waiting_event_is_one_copy_over_three_nights_then_saved_once(self):
        """Review #649, 2: the waiting copy was named by the scraper's uuid, new each night, so the count went
        1, 2, 3, and "linked" counted every copy when the bill came."""
        for night in range(3):
            stats = self.night([bill("HR1")], [event("HR 99")])
            self.assertEqual((stats["linked"], stats["no_bill_found"]), (0, 1), night)
            self.assertEqual(len(list((self.errors / "event_archive").glob("*.json"))), 1, night)
            self.assertFalse(list(self.errors.glob("missing_session/*.json")), night)
        stats = self.night([bill("HR1"), bill("HR99")], [event("HR 99")])
        self.assertEqual((stats["linked"], stats["no_bill_found"]), (1, 0))
        self.assertFalse(list((self.errors / "event_archive").glob("*.json")))
        self.assertEqual(len(list(self.events_dir().glob("*.json"))), 1)

    def test_an_event_naming_no_bill_is_counted_and_kept_once(self):
        for night in range(2):
            stats = self.night([bill("HR1")], [event("")])
            self.assertEqual(stats["no_bill_reference"], 1, night)
            self.assertEqual(len(list((self.errors / "event_archive").glob("*.json"))), 1, night)

    @unittest.skipIf(jsonschema is None, "needs jsonschema")
    def test_saved_events_match_the_schema(self):
        """Review #649, 1: the saved files have a schema (schemas/event.schema.json); all 766 usa-119 files
        were validated against it on 2027-01-01."""
        self.night([bill("HR1"), bill("S3")], [event("HR 1"), event("S 3")])
        saved = list(self.events_dir().glob("*.json"))
        self.assertEqual(len(saved), 2)
        for p in saved:
            jsonschema.validate(json.loads(p.read_text()), SCHEMA)
        with self.assertRaises(jsonschema.ValidationError):  # the scraper's ids must be gone
            jsonschema.validate(dict(event("HR 1"), _id="x"), SCHEMA)

    def test_a_failure_is_counted_and_recorded_not_silent(self):
        with mock.patch("postprocessors.helpers.run_handle_event.handle_event", side_effect=OSError("disk full")):
            stats = self.night([bill("HR1")], [event("HR 1")])
        self.assertEqual((stats["linked"], stats["failed"]), (0, 1))
        (record,) = (self.errors / "event_failed").glob("*.json")
        data = json.loads(record.read_text())
        self.assertEqual((data["error"], data["bill_id"]), ("OSError: disk full", "HR1"))
        # The next night saves it, and the failure record goes.
        stats = self.night([bill("HR1")], [event("HR 1")])
        self.assertEqual((stats["linked"], stats["failed"]), (1, 0))
        self.assertFalse((self.errors / "event_failed").exists())


if __name__ == "__main__":
    unittest.main()
