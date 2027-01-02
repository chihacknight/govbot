#!/usr/bin/env python3
"""Offline tests: an original over 95 MiB isn't kept in refs/govbot/files (GitHub refuses files of 100 MiB or
more, and one would block every save), it goes on the repo's list for a separate store, and a PDF's text is
still kept; the files view refuses any new file over the limit whatever wrote it. Everything at or under the
limit is kept as before. See utils/too_big.py.

The files are made up: zeros in memory, or sparse files on disk, so the tests stay fast.

    cd actions/extract && python3 -m unittest test_too_big
"""
import hashlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
os.environ.pop("EXTRACT_MAX_ORIGINAL_BYTES", None)  # the real limit
from utils import files_branch as fb  # noqa: E402
from utils import text_extraction as te  # noqa: E402
from utils import too_big  # noqa: E402
from utils.two_branch import TwoBranch  # noqa: E402

BILL = "country:us/state:ma/sessions/194th/bills/HD1"
PDF_URL = "https://malegislature.gov/Bills/194/HD1.pdf"
XML_URL = "https://example.org/HD1.xml"


class Limit(unittest.TestCase):
    def test_the_limit_is_95_mib_under_githubs_100(self):
        self.assertEqual(too_big.LIMIT, 95 * 1024 * 1024)
        self.assertLess(too_big.LIMIT, 100 * 1024 * 1024)


class Extract(unittest.TestCase):
    """extract_bill_text_from_metadata with the download faked."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.ws = Path(self.tmp.name) / "ws"
        self.bill = self.ws / BILL
        self.bill.mkdir(parents=True)
        self.files = Path(self.tmp.name) / "scratch" / BILL / "files"  # extract works in the scratch copy
        self.files.mkdir(parents=True)

    def tearDown(self):
        self.tmp.cleanup()

    def metadata(self, url, media_type):
        md = self.bill / "metadata.json"
        md.write_text(json.dumps({"identifier": "HD1", "versions": [
            {"note": "Bill Text", "links": [{"url": url, "media_type": media_type}]}]}))
        return md

    def pdf(self, body, text="AN ACT making appropriations, in many words. " * 20):
        return mock.patch.object(te, "extract_pdf", return_value={"raw_bytes": body, "text": text, "tool": "PyMuPDF",
                                                                  "has_visual_markup": False,
                                                                  "large": {"pages": 2000, "bytes": len(body)}})

    def listed(self):
        f = self.ws / too_big.LIST
        return [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []

    def test_a_pdf_over_the_limit_keeps_its_text_not_its_original_and_is_listed(self):
        body = bytes(too_big.LIMIT + 1)
        md = self.metadata(PDF_URL, "application/pdf")
        with self.pdf(body):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (True, None))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        self.assertFalse((self.files / name).exists())
        text = (self.files / name.replace(".pdf", "_extracted.txt")).read_text()
        self.assertIn(f"Original Not Kept: {too_big.LIMIT + 1} bytes, sha256 {hashlib.sha256(body).hexdigest()}", text)
        self.assertIn("Large Document: 2000 pages", text)
        self.assertIn("AN ACT making appropriations", text)
        [e] = self.listed()
        self.assertEqual({k: e[k] for k in ("bill", "version", "url", "media_type", "bytes", "sha256", "limit_bytes",
                                            "text_kept", "found_by", "path")},
                         {"bill": BILL, "version": "Bill Text", "url": PDF_URL, "media_type": "application/pdf",
                          "bytes": too_big.LIMIT + 1, "sha256": hashlib.sha256(body).hexdigest(),
                          "limit_bytes": too_big.LIMIT, "text_kept": True, "found_by": "extract", "path": None})
        self.assertRegex(e["seen_at"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
        # the next run has it: nothing downloaded, nothing listed again
        with mock.patch.object(te, "extract_pdf", side_effect=AssertionError("downloaded again")):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (True, None))
        self.assertEqual(te.versions_not_held(md, self.files), [])
        self.assertEqual(len(self.listed()), 1)

    def test_a_pdf_at_the_limit_is_kept_as_before(self):
        body = bytes(too_big.LIMIT)
        md = self.metadata(PDF_URL, "application/pdf")
        with self.pdf(body):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (True, None))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        self.assertEqual((self.files / name).stat().st_size, too_big.LIMIT)
        self.assertNotIn("Original Not Kept", (self.files / name.replace(".pdf", "_extracted.txt")).read_text())
        self.assertEqual(self.listed(), [])

    def test_a_text_without_its_original_and_not_listed_isnt_held(self):
        md = self.metadata(PDF_URL, "application/pdf")
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        (self.files / name.replace(".pdf", "_extracted.txt")).write_text("text\n")
        self.assertEqual(te.versions_not_held(md, self.files), ["Bill Text"])

    def test_a_pdf_over_the_limit_with_no_text_is_too_big_and_no_text_layer(self):
        md = self.metadata(PDF_URL, "application/pdf")
        with self.pdf(bytes(too_big.LIMIT + 1), text=None):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "no_text_layer+too_big"))
        self.assertEqual(list(self.files.iterdir()), [])
        self.assertEqual([e["text_kept"] for e in self.listed()], [False])

    def test_an_xml_page_over_the_limit_isnt_parsed_or_kept_and_is_listed_once(self):
        md = self.metadata(XML_URL, "text/xml")
        body = b"<?xml version='1.0'?>" + bytes(too_big.LIMIT)
        with mock.patch.object(te, "download_bill_text", return_value=body), \
                mock.patch.object(te, "extract_text_from_xml", side_effect=AssertionError("parsed")):
            for _ in range(2):  # downloaded again next time (no text to hold), listed once
                self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "too_big"))
        self.assertEqual(list(self.files.iterdir()), [])
        [e] = self.listed()
        self.assertEqual((e["url"], e["bytes"], e["text_kept"]), (XML_URL, len(body), False))


def sparse(path: Path, size: int):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        f.truncate(size)


class FilesGuard(unittest.TestCase):
    """FilesView.record: nothing over the limit enters refs/govbot/files, whatever wrote it."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        subprocess.run(["git", "init", "-q", "--bare", str(root / "view.git")], check=True)
        self.view = fb.FilesView(root / "view.git")
        self.view.held = set()
        self.ws, self.scratch = root / "ws", root / "scratch"
        self.folder = self.scratch / BILL / "files"
        (self.ws / BILL).mkdir(parents=True)
        (self.ws / BILL / "metadata.json").write_text("{}")

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_new_file_over_the_limit_is_left_out_loudly_and_the_rest_recorded(self):
        sparse(self.folder / "huge.pdf", too_big.LIMIT + 1)
        (self.folder / "huge_extracted.txt").write_text("words\n")
        seen = []
        err = io.StringIO()
        with redirect_stderr(err):
            got = self.view.record(BILL, self.folder, on_too_big=lambda *a: seen.append(a))
        self.assertEqual(got, [f"{BILL}/files/huge_extracted.txt"])
        self.assertEqual(list(self.view.pending), [f"{BILL}/files/huge_extracted.txt"])
        self.assertEqual([(p, n) for p, _, n in seen], [(f"{BILL}/files/huge.pdf", too_big.LIMIT + 1)])
        self.assertIn(f"::error::{BILL}/files/huge.pdf is {too_big.LIMIT + 1} bytes", err.getvalue())

    def test_one_already_on_files_unchanged_stays_and_says_nothing(self):
        sparse(self.folder / "big.pdf", too_big.LIMIT + 1)
        oid = subprocess.run(["git", "hash-object", str(self.folder / "big.pdf")], capture_output=True,
                             text=True).stdout.strip()
        self.view.entries[f"{BILL}/files/big.pdf"] = ("100644", oid)
        err = io.StringIO()
        with redirect_stderr(err):
            self.assertEqual(self.view.record(BILL, self.folder, on_too_big=lambda *a: self.fail(a)), [])
        self.assertEqual(err.getvalue(), "")

    def test_extract_lists_what_the_guard_left_out(self):
        sparse(self.folder / "huge.pdf", too_big.LIMIT + 1)
        tb = TwoBranch(self.ws, self.view, self.scratch, build_every=1000, checkpoint_seconds=10 ** 9)
        with redirect_stderr(io.StringIO()):
            tb.done(self.ws / BILL / "metadata.json")
        [e] = [json.loads(x) for x in (self.ws / too_big.LIST).read_text().splitlines()]
        self.assertEqual({k: e[k] for k in ("bill", "url", "path", "bytes", "found_by", "text_kept")},
                         {"bill": BILL, "url": None, "path": f"{BILL}/files/huge.pdf", "bytes": too_big.LIMIT + 1,
                          "found_by": "files guard", "text_kept": False})
        self.assertEqual(e["sha256"], hashlib.sha256(bytes(too_big.LIMIT + 1)).hexdigest())  # a sparse file is zeros
        self.assertEqual(self.view.pending, {})


if __name__ == "__main__":
    unittest.main()
