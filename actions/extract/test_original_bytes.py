#!/usr/bin/env python3
"""Offline tests: bill originals (HTML/XML) are kept exactly as the server sent them.

Before this, HTML/XML were saved from `response.text`. For a text/html response that
names no charset, requests decodes as Latin-1, so a UTF-8 page saved back as UTF-8
came out mangled (every DE, WA and WV original: a byte-order mark became "ï»¿",
"’" became "â€™"). And asking for brotli ("br") without the brotli package left
KS's originals as still-compressed bytes.

    cd actions/extract && python3 test_original_bytes.py
"""

import unittest

import requests

from utils import common
from utils import html_extractor as H
from utils.xml_extractor import extract_text_from_xml

# Shaped like WA's lawfilesext .htm: UTF-8 with a byte-order mark, no charset in the header.
WA_LIKE = (
    "﻿<!DOCTYPE html><html><head><title>HB 1000</title></head><body>"
    "<p>AN ACT Relating to the state’s duty; amending RCW 43.01 § 2.</p>"
    + "<p>Sec. 1. The legislature finds that a real bill runs long.</p>" * 10
    + "</body></html>"
).encode("utf-8")

XML_BILL = (
    '<?xml version="1.0" encoding="UTF-8"?><bill><title>Duty’s act</title>'
    "<section>Sec. 1. § 2 is amended.</section></bill>"
).encode("utf-8")


def response(body, content_type):
    r = requests.Response()
    r._content = body
    r.status_code = 200
    r.headers["content-type"] = content_type
    r.encoding = requests.utils.get_encoding_from_headers(r.headers)
    return r


class OriginalBytes(unittest.TestCase):
    def test_old_way_mangled_it(self):
        # Documents the bug this fixes: .text guesses Latin-1 for text/html without a charset.
        r = response(WA_LIKE, "text/html")
        self.assertNotEqual(r.text.encode("utf-8"), WA_LIKE)
        self.assertTrue(r.text.encode("utf-8").startswith(b"\xc3\xaf\xc2\xbb\xc2\xbf"))

    def test_html_download_returns_the_servers_bytes(self):
        fetch = lambda url, **kw: response(WA_LIKE, "text/html")
        got = H.download_html_content("https://lawfilesext.leg.wa.gov/x.htm", fetch, None)
        self.assertEqual(got, WA_LIKE)

    def test_congress_path_is_not_used_for_other_hosts(self):
        fetch = lambda url, **kw: response(WA_LIKE, "text/html")
        def congress(url):
            raise AssertionError("congress.gov helper called for a state site")
        H.download_html_content("https://lawfilesext.leg.wa.gov/x.htm", fetch, congress)

    def test_xml_download_returns_the_servers_bytes(self):
        saved = common.download_with_retry
        try:
            common.download_with_retry = lambda url, **kw: response(XML_BILL, "text/xml")
            self.assertEqual(common.download_bill_text("https://x/bill.xml"), XML_BILL)
            # an XML body with a byte-order mark and a vague content type still passes the check
            common.download_with_retry = lambda url, **kw: response(b"\xef\xbb\xbf" + XML_BILL, "application/octet-stream")
            self.assertEqual(common.download_bill_text("https://x/bill.xml"), b"\xef\xbb\xbf" + XML_BILL)
            # anything that isn't XML is still refused
            common.download_with_retry = lambda url, **kw: response(b"<html>nope</html>", "text/html")
            self.assertIsNone(common.download_bill_text("https://x/bill.xml"))
        finally:
            common.download_with_retry = saved

    def test_html_text_from_bytes_is_not_mangled(self):
        out = H.extract_text_from_html(WA_LIKE)
        self.assertIn("state’s duty", out["raw_text"])
        self.assertIn("§ 2", out["raw_text"])
        self.assertNotIn("â€", out["raw_text"])  # the mangled form of "’"
        self.assertFalse(out["is_placeholder"])

    def test_placeholder_check_takes_bytes(self):
        shell = b"<html><body>Please enable JavaScript to continue.</body></html>"
        self.assertTrue(H.extract_text_from_html(shell)["is_placeholder"])

    def test_xml_text_from_bytes(self):
        out = extract_text_from_xml(XML_BILL)
        self.assertEqual(out["title"], "Duty’s act")
        self.assertIn("§ 2 is amended", out["raw_text"])

    def test_no_brotli_requested(self):
        # requests can't undo brotli without the brotli package; KS's originals came back compressed.
        self.assertNotIn("br", common.get_realistic_headers()["Accept-Encoding"].replace(" ", "").split(","))


if __name__ == "__main__":
    unittest.main()
