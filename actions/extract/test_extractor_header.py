#!/usr/bin/env python3
"""Offline tests: the header of *_extracted.txt names the tool that read the text, and its version.

Before this, the header didn't say, so nobody could re-run the extraction and check it (for
PDFs extract tries pdfplumber, then PyPDF2, then PyMuPDF).

    cd actions/extract && python3 test_extractor_header.py
"""

import platform
import unittest
from importlib import metadata

from utils import pdf_extractor
from utils.extractor_info import extractor_for, header_lines

PY = f"Python {platform.python_version()}"


def one_page_pdf(words):
    """A minimal one-page PDF with a text layer, written by hand (no PDF library needed)."""
    stream = f"BT /F1 12 Tf 72 720 Td ({words}) Tj ET".encode()
    objs = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R"
        b" /Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    out, offsets = b"%PDF-1.4\n", []
    for i, body in enumerate(objs, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    return out


class ExtractorHeader(unittest.TestCase):
    def test_xml_and_html(self):
        self.assertEqual(extractor_for("text/xml"), ("Python xml.etree.ElementTree", PY))
        tool, version = extractor_for("text/html")
        self.assertEqual(tool, "BeautifulSoup html.parser")
        self.assertEqual(version, f"beautifulsoup4 {metadata.version('beautifulsoup4')}, {PY}")
        # xhtml is read as XML by extract (it checks "xml" first), so it says so
        self.assertEqual(extractor_for("application/xhtml+xml")[0], "Python xml.etree.ElementTree")

    def test_pdf_names_the_tool_that_worked(self):
        tool, version = extractor_for("application/pdf", "pdfplumber")
        self.assertEqual(tool, "pdfplumber")
        self.assertIn(f"pdfplumber {metadata.version('pdfplumber')}", version)
        self.assertIn("pdfminer.six ", version)
        self.assertEqual(extractor_for("application/pdf", "PyMuPDF")[0], "PyMuPDF")

    def test_nothing_claimed_when_unknown(self):
        self.assertIsNone(extractor_for("application/pdf"))  # no tool given
        self.assertIsNone(extractor_for("application/pdf", "something else"))
        self.assertEqual(header_lines("application/pdf"), "")

    def test_header_lines(self):
        lines = header_lines("text/xml")
        self.assertEqual(lines, f"Extracted With: Python xml.etree.ElementTree\nExtractor Version: {PY}\n")

    def test_pdf_reader_returns_its_tool(self):
        text, tool = pdf_extractor._extract_pages_text(one_page_pdf("Sec. 1. A real bill."))
        self.assertIn("A real bill", text)
        self.assertEqual(tool, "pdfplumber")
        self.assertEqual(pdf_extractor._extract_pages_text(b"not a pdf"), (None, None))


if __name__ == "__main__":
    unittest.main()
