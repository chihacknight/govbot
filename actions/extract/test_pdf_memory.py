#!/usr/bin/env python3
"""Offline tests: reading a PDF keeps one page's layout in memory at a time, and a PDF over the full-read
limits gets the light read, which says so in its text's header.

Why: on 2026-12-12 one MA document (HD5904, a pension board's report of tables) took govbot extract to
6.3 GB in 12 minutes: pdfplumber keeps each page's parsed layout until the page is closed, and nothing
closed them. The PDFs here are generated (no download).

    cd actions/extract && python3 -m unittest test_pdf_memory
"""

import tracemalloc
import unittest
from unittest import mock

from pdfplumber.page import Page

from utils import pdf_extractor as px


def write_pdf(page_streams):
    """A PDF with one page per content stream (Helvetica as F1), written by hand: no PDF library needed."""
    objs = [b"<< /Type /Catalog /Pages 2 0 R >>", None, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    kids = []
    for stream in page_streams:
        objs.append(b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream")
        objs.append(b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents %d 0 R"
                    b" /Resources << /Font << /F1 3 0 R >> >> >>" % len(objs))
        kids.append(len(objs))
    objs[1] = b"<< /Type /Pages /Kids [" + b" ".join(b"%d 0 R" % k for k in kids) + b"] /Count %d >>" % len(kids)
    out, offsets = b"%PDF-1.4\n", []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    return out


def table_pdf(pages, rows=25, cols=6):
    """Pages of table rows, each row with a ruled line and a thin bar under it (like a report of tables)."""
    streams = []
    for p in range(pages):
        ops = []
        for r in range(rows):
            y = 750 - r * 15
            ops += [f"BT /F1 8 Tf {40 + c * 90} {y} Td (P{p} R{r} C{c} 1,234,567.89) Tj ET" for c in range(cols)]
            ops.append(f"0.5 w 36 {y - 3} m 576 {y - 3} l S")
            ops.append(f"{36 + (r % cols) * 90} {y - 4} 80 1 re f")
        streams.append("\n".join(ops).encode())
    return write_pdf(streams)


def text_pdf(pages):
    """Pages of text with no lines or rectangles: the markup check reads every page and finds nothing."""
    return write_pdf([f"BT /F1 12 Tf 72 720 Td (Page {p} of the bill) Tj ET".encode() for p in range(pages)])


class Download:
    """Stands in for download_with_retry: hands back the given bytes."""

    def __init__(self, body):
        self.content = body

    def __call__(self, url, **kwargs):
        return self


class PagesAreClosed(unittest.TestCase):
    """When a page is read, every page read before it has been closed. (pdfplumber also closes all loaded
    pages when the PDF itself closes, but by then they have all been held at once.)"""

    def run_watching_pages(self, fn, pdf):
        real_close, real_text, real_lines = Page.close, Page.extract_text, Page.lines
        read, closed, open_when_read = [], set(), []

        def touch(page):
            n = page.page_number
            if n not in read:
                open_when_read.append(sorted(set(read) - closed))
                read.append(n)

        def close(page):
            closed.add(page.page_number)
            real_close(page)

        def extract_text(page, *a, **k):
            touch(page)
            return real_text(page, *a, **k)

        def lines(page):
            touch(page)
            return real_lines.fget(page)

        with mock.patch.object(Page, "close", autospec=True, side_effect=close), \
                mock.patch.object(Page, "extract_text", autospec=True, side_effect=extract_text), \
                mock.patch.object(Page, "lines", property(lines)):
            result = fn(pdf)
        return result, read, closed, open_when_read

    def test_text_read_closes_each_page_before_the_next(self):
        (text, tool), read, closed, open_when_read = self.run_watching_pages(px._extract_pages_text, text_pdf(7))
        self.assertIn("Page 6 of the bill", text)
        self.assertEqual(read, list(range(1, 8)))
        self.assertEqual(open_when_read, [[]] * 7)
        self.assertEqual(closed, set(range(1, 8)))

    def test_markup_check_closes_each_page_before_the_next(self):
        found, read, closed, open_when_read = self.run_watching_pages(px._has_visual_markup, text_pdf(5))
        self.assertFalse(found)
        self.assertEqual(read, list(range(1, 6)))
        self.assertEqual(open_when_read, [[]] * 5)
        self.assertEqual(closed, set(range(1, 6)))

    def test_markup_check_stops_at_the_first_page_with_a_mark(self):
        found, read, closed, _ = self.run_watching_pages(px._has_visual_markup, table_pdf(4, rows=5))
        self.assertTrue(found)  # the bar under the first row overlaps its characters
        self.assertEqual(read, [1])
        self.assertIn(1, closed)


class MemoryStaysBounded(unittest.TestCase):
    def test_a_many_page_table_pdf_holds_about_one_page(self):
        px._extract_pages_text(table_pdf(1))  # imports and first-use caches, outside the measurement
        pdf = table_pdf(12)
        tracemalloc.start()
        try:
            text, tool = px._extract_pages_text(pdf)
            _, peak = tracemalloc.get_traced_memory()
        finally:
            tracemalloc.stop()
        self.assertEqual(tool, "pdfplumber")
        self.assertIn("P11 R24 C5", text)
        # Before pages were closed this was about 80 MB (12 pages × about 6.5 MB each); closed, under 10 MB.
        self.assertLess(peak, 40_000_000, f"peak {peak / 1e6:.0f} MB")


class LargeDocumentGetsTheLightRead(unittest.TestCase):
    def test_over_the_page_limit(self):
        with mock.patch.object(px, "MAX_FULL_READ_PAGES", 5), \
                mock.patch.object(px, "_has_visual_markup", side_effect=AssertionError("markup check ran")), \
                mock.patch.object(px, "_extract_pages_text", side_effect=AssertionError("full read ran")):
            r = px.extract_pdf("https://example.org/big.pdf", Download(table_pdf(8, rows=4)))
        self.assertEqual(r["large"], {"pages": 8, "bytes": len(r["raw_bytes"])})
        self.assertFalse(r["has_visual_markup"])
        self.assertIn(r["tool"], ("PyMuPDF", "pdfplumber"))  # PyMuPDF where installed (extract's Pipfile)
        self.assertIn("P7 R3 C5", r["text"])

    def test_over_the_byte_limit(self):
        pdf = text_pdf(2)
        with mock.patch.object(px, "MAX_FULL_READ_BYTES", len(pdf) - 1):
            r = px.extract_pdf("https://example.org/big.pdf", Download(pdf))
        self.assertEqual(r["large"], {"pages": 2, "bytes": len(pdf)})

    def test_under_both_limits_is_read_in_full(self):
        r = px.extract_pdf("https://example.org/bill.pdf", Download(text_pdf(2)))
        self.assertIsNone(r["large"])
        self.assertEqual(r["tool"], "pdfplumber")

    def test_the_header_line_says_so_in_the_form_the_substance_builder_reads(self):
        line = px.large_header_line({"pages": 412, "bytes": 9_876_543})
        self.assertTrue(line.endswith("\n"))
        self.assertRegex(line, r"^Large Document: 412 pages, 9876543 bytes -- over govbot's full-read limit")
        self.assertIn("not checked for struck-through (deleted) words", line)
        self.assertRegex(px.large_header_line({"pages": None, "bytes": 5}), r"^Large Document: unknown pages, 5 bytes")


if __name__ == "__main__":
    unittest.main(verbosity=2)
