#!/usr/bin/env python3
"""Offline tests: a version that gets no text while another version of the bill does is recorded per link
(_processing.text_extraction_version_failures), tried again after 15 days or when the bill changes, and cleared when
it gets its text; an image-only PDF's original is kept. Downloads are stubbed.

    cd actions/extract && python3 -m unittest test_version_failures
"""
import io
import json
import sys
import tempfile
import unittest
from datetime import datetime, timedelta
from pathlib import Path
from contextlib import redirect_stdout
from unittest import mock

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from utils import text_extraction as T  # noqa: E402

# MP HB24-10 and HLB24-60 (run 53186023409, 2027-01-01T19:13Z): the bill text had no text layer / was a 404, the
# P.L. / local law beside it was read.
BILL = "https://cnmileg.net/documents/house/hse_bills/24/HB24-10.pdf"
LAW = "https://cnmileg.net/documents/files/24TH%20UPDATE/PL%2024-38%20(HB%2024-10%20Change%20of%20Name%20Procedure).pdf"
GONE = "https://cnmileg.net/documents/house/hse_lb/24/HLB24-60.pdf"
SCAN = b"%PDF-1.4 a scan, no text layer"


def pdf(url):
    return {"url": url, "media_type": "application/pdf"}


def site(pages):
    """extract_pdf stubbed: pages maps a URL to its text (None: a PDF with no text layer); a URL not in it is a 404."""
    def extract_pdf(url, _):
        if url not in pages:
            return None
        return {"raw_bytes": SCAN if pages[url] is None else b"%PDF-1.4 " + pages[url].encode(), "text": pages[url],
                "has_visual_markup": False, "tool": "pdfplumber" if pages[url] else None, "large": None}
    return extract_pdf


def ago(days):
    return (datetime.utcnow() - timedelta(days=days)).isoformat() + "Z"


class Extract(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.files = self.dir / "files"
        self.files.mkdir()
        self.md = self.dir / "metadata.json"
        T.reset_error_tracking()

    def tearDown(self):
        self.tmp.cleanup()

    def run_bill(self, versions, pages):
        self.md.write_text(json.dumps({"identifier": "HB 24-10", "versions": [
            {"note": n, "date": "2024-05-05", "links": [pdf(u)]} for n, u in versions]}))
        got = {}
        with mock.patch.object(T, "extract_pdf", site(pages)):
            ok = T.extract_bill_text_from_metadata(self.md, self.files, got)
        return ok, got

    def test_a_version_that_fails_beside_one_that_reads_is_listed_with_its_reason(self):
        ok, got = self.run_bill([("HB 24-10", BILL), ("HLB 24-60", GONE), ("P.L. 24-38", LAW)],
                                {BILL: None, LAW: "AN ACT to change the name procedure"})
        self.assertEqual(ok, (True, None))  # the bill counts as extracted, as before
        self.assertEqual(got, {BILL: {"version": "HB 24-10", "reason": "no_text_layer"},
                               GONE: {"version": "HLB 24-60", "reason": "download_failed"}})

    def test_an_image_only_pdf_is_kept_without_text(self):
        self.run_bill([("HB 24-10", BILL), ("P.L. 24-38", LAW)], {BILL: None, LAW: "AN ACT"})
        _, name, text_name, _ = T.candidate_paths(BILL, "application/pdf", "HB 24-10", self.files)
        self.assertEqual((self.files / name).read_bytes(), SCAN)  # byte for byte
        self.assertFalse((self.files / text_name).exists())
        # ...so it's never taken for a version held: the next try downloads it again
        asked = []
        pages = {BILL: None, LAW: "AN ACT"}
        with mock.patch.object(T, "extract_pdf", lambda url, f: asked.append(url) or site(pages)(url, f)):
            T.extract_bill_text_from_metadata(self.md, self.files, {})
        self.assertEqual(asked, [BILL])  # the law is held: not asked for

    def test_an_image_only_pdf_too_large_to_push_isnt_kept_and_is_still_recorded(self):
        out = io.StringIO()
        with mock.patch.object(T, "MAX_ORIGINAL_BYTES", len(SCAN) - 1), redirect_stdout(out):
            ok, got = self.run_bill([("HB 24-10", BILL), ("P.L. 24-38", LAW)], {BILL: None, LAW: "AN ACT"})
        self.assertEqual((ok, got), ((True, None), {BILL: {"version": "HB 24-10", "reason": "no_text_layer"}}))
        _, name, _, _ = T.candidate_paths(BILL, "application/pdf", "HB 24-10", self.files)
        self.assertFalse((self.files / name).exists())
        self.assertIn(f"::warning::Not keeping the PDF without text {self.files / name} ({len(SCAN)} bytes)", out.getvalue())
        # at the limit it's kept
        with mock.patch.object(T, "MAX_ORIGINAL_BYTES", len(SCAN)):
            self.run_bill([("HB 24-10", BILL), ("P.L. 24-38", LAW)], {BILL: None, LAW: "AN ACT"})
        self.assertEqual((self.files / name).read_bytes(), SCAN)
        self.assertEqual(T.MAX_ORIGINAL_BYTES, 95 * 1024 * 1024)

    def test_a_404_keeps_nothing(self):
        self.run_bill([("HLB 24-60", GONE), ("P.L. 24-38", LAW)], {LAW: "AN ACT"})
        self.assertFalse([p for p in self.files.iterdir() if p.name.startswith("HLB24-60")])
        self.assertEqual(len(list(self.files.iterdir())), 2)  # the law and its text

    def test_a_version_read_from_its_second_link_is_not_listed(self):
        self.md.write_text(json.dumps({"identifier": "HB1", "versions": [
            {"note": "Introduced", "links": [{"url": "https://x.org/a.htm", "media_type": "text/html"}, pdf(LAW)]}]}))
        got = {}
        with mock.patch.object(T, "extract_pdf", site({LAW: "AN ACT"})), \
                mock.patch.object(T, "download_html_content", lambda *a: None):
            self.assertEqual(T.extract_bill_text_from_metadata(self.md, self.files, got), (True, None))
        self.assertEqual(got, {})

    def test_every_version_failing_is_the_bills_mark_as_before(self):
        ok, got = self.run_bill([("HB 24-10", BILL), ("HLB 24-60", GONE)], {BILL: None})
        self.assertEqual(ok, (False, "download_failed+no_text_layer"))


class NullMediaType(unittest.TestCase):
    """A link whose media_type is null (DC's July-2026 archive, B26-0207) is skipped, not an error for the bill."""

    def test_a_null_media_type_is_no_candidate_and_the_rest_are_tried(self):
        links = [{"url": "https://lims.dccouncil.gov/x", "media_type": None}, pdf(LAW)]
        self.assertEqual(T.version_candidates(links), [(LAW, "application/pdf")])
        self.assertEqual(T.version_candidates([{"url": "https://x.org/a", "media_type": None}]), [])
        with tempfile.TemporaryDirectory() as tmp:
            md, files = Path(tmp) / "metadata.json", Path(tmp) / "files"
            files.mkdir()
            md.write_text(json.dumps({"identifier": "B26-0207", "versions": [
                {"note": "Introduced", "links": links}, {"note": "Draft", "links": [{"url": "https://x.org/a", "media_type": None}]}]}))
            self.assertEqual(T.versions_not_held(md, files), ["Introduced"])
            with mock.patch.object(T, "extract_pdf", site({LAW: "AN ACT"})):
                self.assertEqual(T.extract_bill_text_from_metadata(md, files, {}), (True, None))


class Stamp(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.md = Path(self.tmp.name) / "metadata.json"
        self.md.write_text(json.dumps({"identifier": "HB1"}))

    def tearDown(self):
        self.tmp.cleanup()

    def proc(self):
        return json.loads(self.md.read_text())["_processing"]

    def test_written_with_the_stamp_replaced_and_cleared(self):
        for two_branch in (True, False):
            more = ("", "") if two_branch else ()
            T.update_text_extraction_timestamp(self.md, "2027-01-01T19:13:13Z", *more,
                                               version_failures={GONE: {"version": "HLB 24-60", "reason": "download_failed"}})
            p = self.proc()
            self.assertEqual(p[T.VERSION_FAILURES], {GONE: {"version": "HLB 24-60", "reason": "download_failed",
                                                            "checked_at": "2027-01-01T19:13:13Z"}})
            self.assertEqual(p["text_extraction_latest_update"], "2027-01-01T19:13:13Z")
            T.update_text_extraction_timestamp(self.md, "2027-01-17T08:00:00Z", *more)  # it got its text
            self.assertNotIn(T.VERSION_FAILURES, self.proc())

    def test_the_bills_unavailable_mark_replaces_it(self):
        T.update_text_extraction_timestamp(self.md, "2027-01-01T00:00:00Z", "", "",
                                           {GONE: {"version": "HLB 24-60", "reason": "download_failed"}})
        T.mark_bill_unavailable(self.md, "download_failed", "2027-01-02T00:00:00Z", "", "")
        self.assertNotIn(T.VERSION_FAILURES, self.proc())


class Retry(unittest.TestCase):
    """should_skip_bill_for_text_extraction with a record: done until 15 days, then tried again."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.bill = Path(self.tmp.name) / "HB1"
        self.bill.mkdir()
        (self.bill / "substance.jsonl").write_text("{}\n")

    def tearDown(self):
        self.tmp.cleanup()

    def skips(self, checked_at, two_branch=True, **more):
        at = checked_at if isinstance(checked_at, str) else ago(checked_at)
        proc = {"logs_latest_update": "2026-09-23T18:23:39Z", "text_extraction_latest_update": at,
                "text_extraction_from_logs_update": "2026-09-23T18:23:39Z", "text_extraction_from_content_update": "",
                T.VERSION_FAILURES: {GONE: {"version": "HLB 24-60", "reason": "download_failed", "checked_at": at}}}
        proc.update(more)
        (self.bill / "metadata.json").write_text(json.dumps({"identifier": "HB1", "_processing": proc}))
        return T.should_skip_bill_for_text_extraction(self.bill / "metadata.json", two_branch=two_branch)

    def test_done_until_15_days(self):
        for days in (0, 1, 14):
            self.assertTrue(self.skips(days), days)  # no nightly re-extract
        for days in (15, 40):
            self.assertFalse(self.skips(days), days)

    def test_sooner_when_the_bill_changes(self):
        self.assertFalse(self.skips(1, content_latest_update="2027-01-03T00:00:00Z"))
        self.assertFalse(self.skips(1, logs_latest_update="2027-01-03T00:00:00Z"))

    def test_a_time_that_cant_be_read_is_tried_again(self):
        self.assertFalse(self.skips("yesterday"))

    def test_a_time_with_an_offset_is_read(self):
        for days, skip in ((1, True), (15, False)):
            t = datetime.utcnow() - timedelta(days=days)
            self.assertEqual(self.skips(t.isoformat() + "+00:00"), skip, days)
            # the same moment written in Chicago time
            self.assertEqual(self.skips((t - timedelta(hours=6)).isoformat() + "-06:00"), skip, days)

    def test_the_old_layout_too(self):
        (self.bill / "substance.jsonl").unlink()
        (self.bill / "files").mkdir()
        (self.bill / "files" / "a_extracted.txt").write_text("words")
        self.assertTrue(self.skips(1, two_branch=False))
        self.assertFalse(self.skips(15, two_branch=False))


class NotHeld(unittest.TestCase):
    """versions_not_held (a rebuild's check): a version with a record is its own retry's, not the rebuild's."""

    def test_a_recorded_version_isnt_not_held_an_unrecorded_one_is(self):
        with tempfile.TemporaryDirectory() as tmp:
            md, files = Path(tmp) / "metadata.json", Path(tmp) / "files"
            files.mkdir()
            _, name, _, _ = T.candidate_paths(BILL, "application/pdf", "HB 24-10", files)
            (files / name).write_bytes(SCAN)  # kept without text
            versions = [{"note": "HB 24-10", "links": [pdf(BILL)]}, {"note": "HLB 24-60", "links": [pdf(GONE)]}]
            md.write_text(json.dumps({"versions": versions}))
            self.assertEqual(T.versions_not_held(md, files), ["HB 24-10", "HLB 24-60"])  # no record: fetched once
            rec = {u: {"version": n, "reason": r, "checked_at": ago(1)}
                   for u, n, r in ((BILL, "HB 24-10", "no_text_layer"), (GONE, "HLB 24-60", "download_failed"))}
            md.write_text(json.dumps({"versions": versions, "_processing": {T.VERSION_FAILURES: rec}}))
            self.assertEqual(T.versions_not_held(md, files), [])
            # keyed by URL: the scraper relabelling the note changes nothing
            versions[1]["note"] = "HLB 24-60, HD1"
            md.write_text(json.dumps({"versions": versions, "_processing": {T.VERSION_FAILURES: rec}}))
            self.assertEqual(T.versions_not_held(md, files), [])


if __name__ == "__main__":
    unittest.main()
