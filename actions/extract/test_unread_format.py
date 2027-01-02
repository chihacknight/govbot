#!/usr/bin/env python3
"""Offline tests: a version posted only in a format extract doesn't read (PR's old Word .doc files) gives the bill a
reason that says so ("word_not_read", "format_not_read"), not "no_versions_found", and nothing is downloaded for it.
Word .docx is read (test_docx_reader).

    cd actions/extract && python3 -m unittest test_unread_format
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from utils import text_extraction as T  # noqa: E402

DOC = {"url": "https://sutra.oslpr.org/SutraFilesGen/155558/PC0595.doc", "media_type": "application/msword"}
DOCX = {"url": "https://sutra.oslpr.org/SutraFiles/anejos/PC0595-inf.DOCX?x=1", "media_type": ""}  # by its name only
DOCX_TYPED = {"url": "https://example.org/a", "media_type": "application/vnd.openxmlformats-officedocument.wordprocessingml.document"}
PDF = {"url": "https://example.org/PC0595.pdf", "media_type": "application/pdf"}


def no_download(*a, **k):
    raise AssertionError(f"downloaded {a}")


class UnreadFormat(unittest.TestCase):
    def test_word_by_media_type_or_name(self):
        self.assertEqual(T.unread_format([DOC]), "word_not_read")
        self.assertEqual(T.unread_format([{"url": "https://example.org/PC0595.DOC", "media_type": ""}]), "word_not_read")

    def test_a_docx_is_read_by_media_type_or_name(self):
        for links in ([DOCX], [DOCX_TYPED], [DOC, DOCX]):
            self.assertIsNone(T.unread_format(links), links)

    def test_a_link_extract_reads_wins(self):
        self.assertIsNone(T.unread_format([DOC, PDF]))
        self.assertIsNone(T.unread_format([{"url": "https://example.org/a.htm", "media_type": "text/html"}, DOC]))

    def test_other_types_not_read(self):
        wpd = {"url": "https://example.org/a.wpd", "media_type": "application/wordperfect"}
        plain = {"url": "https://example.org/a.txt", "media_type": "text/plain"}  # listed, never downloaded
        self.assertEqual(T.unread_format([wpd]), "format_not_read")
        self.assertEqual(T.unread_format([plain]), "format_not_read")
        self.assertEqual(T.unread_format([plain, DOC]), "word_not_read")

    def test_no_links_is_none(self):
        self.assertIsNone(T.unread_format([]))
        self.assertIsNone(T.unread_format([{"media_type": "application/msword"}]))  # no url


class ExtractReason(unittest.TestCase):
    """extract_bill_text_from_metadata on one bill, the downloads stubbed: a Word-only version is never downloaded."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        T.reset_error_tracking()

    def tearDown(self):
        self.tmp.cleanup()

    def run_bill(self, versions, pdf=no_download):
        md = self.dir / "metadata.json"
        md.write_text(json.dumps({"identifier": "PC 595", "versions": [
            {"note": n, "date": "2025-05-05", "links": links} for n, links in versions.items()]}))
        (self.dir / "files").mkdir(exist_ok=True)
        with mock.patch.object(T, "extract_pdf", pdf), mock.patch.object(T, "download_bill_text", no_download), \
                mock.patch.object(T, "download_html_content", no_download), \
                mock.patch.object(T, "download_with_retry", no_download):  # a .docx is fetched with it
            return T.extract_bill_text_from_metadata(md, self.dir / "files")

    def test_word_only_is_word_not_read_and_downloads_nothing(self):
        self.assertEqual(self.run_bill({"Radicado": [DOC], "Informe": [DOC]}), (False, "word_not_read"))

    def test_word_and_a_pdf_uses_the_pdf(self):
        asked = []

        def pdf(url, _):
            asked.append(url)
            return {"raw_bytes": b"%PDF", "text": "Para enmendar la ley", "has_visual_markup": False,
                    "tool": "pdfplumber", "large": None}
        self.assertEqual(self.run_bill({"Radicado": [DOC, PDF]}, pdf=pdf), (True, None))
        self.assertEqual(asked, [PDF["url"]])
        self.assertTrue(list((self.dir / "files").glob("*_extracted.txt")))

    def test_word_beside_a_failed_pdf_names_both(self):
        with mock.patch.object(T, "get_last_download_error", lambda: "HTTP 404"):
            got = self.run_bill({"Radicado": [DOC], "Enrolled": [PDF]}, pdf=lambda url, _: None)
        self.assertEqual(got, (False, "download_failed+word_not_read"))

    def test_word_beside_an_extracted_pdf_is_a_success(self):
        pdf = lambda url, _: {"raw_bytes": b"%PDF", "text": "Ley", "has_visual_markup": False, "tool": "pdfplumber",
                              "large": None}
        self.assertEqual(self.run_bill({"Radicado": [DOC], "Enrolled": [PDF]}, pdf=pdf), (True, None))

    def test_other_format_only_is_format_not_read(self):
        wpd = {"url": "https://example.org/a.wpd", "media_type": "application/wordperfect"}
        self.assertEqual(self.run_bill({"Radicado": [wpd]}), (False, "format_not_read"))

    def test_no_links_at_all_is_unchanged(self):
        self.assertEqual(self.run_bill({"Radicado": []}), (False, "no_versions_found"))
        self.assertEqual(self.run_bill({}), (True, None))  # no versions: not an error, as before

    def test_a_word_only_version_is_not_a_version_not_held(self):
        # a substance rebuild marks versions extract would download and files/ lacks; a .doc file isn't one, so
        # its bill isn't sent down the full path every rebuild for nothing
        md = self.dir / "metadata.json"
        md.write_text(json.dumps({"versions": [{"note": "Radicado", "links": [DOC]}, {"note": "Ley", "links": [PDF]}]}))
        self.assertEqual(T.versions_not_held(md, self.dir / "files"), ["Ley"])


if __name__ == "__main__":
    unittest.main()
