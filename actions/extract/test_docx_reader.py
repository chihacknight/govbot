#!/usr/bin/env python3
"""Offline tests: extract reads Word (.docx) versions with python-docx, keeping struck-through, underlined and
tracked-change words visible; tells a file's format by its first bytes; leaves old Word (.doc) unread
(word_not_read); and keeps today's preference when a version also has a PDF or HTML link. Made-up Word files.

    cd actions/extract && python3 -m unittest test_docx_reader      (needs python-docx)
"""
import io
import json
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from utils import text_extraction as T  # noqa: E402
from utils import docx_extractor as D  # noqa: E402
from utils.extractor_info import extractor_for, header_lines  # noqa: E402

DOCX_TYPE = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
DOC = {"url": "https://sutra.oslpr.org/SutraFilesGen/155558/PC0595.doc", "media_type": "application/msword"}
DOCX = {"url": "https://sutra.oslpr.org/SutraFilesGen/1/PC0028-ee.docx", "media_type": DOCX_TYPE}
DOCX_BY_NAME = {"url": "https://sutra.oslpr.org/SutraFiles/anejos/PC0595-inf.DOCX?x=1", "media_type": ""}
PDF = {"url": "https://example.org/PC0595.pdf", "media_type": "application/pdf"}
HTML = {"url": "https://example.org/PC0595.htm", "media_type": "text/html"}
OLE2 = D.OLE2_MAGIC + b"\x00" * 504  # the start of an old binary Word file
# a password-protected .docx is an OLE2 file holding these streams (the names in its directory are UTF-16)
ENCRYPTED = D.OLE2_MAGIC + b"\x00" * 504 + "EncryptionInfo".encode("utf-16-le") + "EncryptedPackage".encode("utf-16-le")


def damaged(body):
    """body with its first central-directory entry claiming zip version 13.0: zipfile raises NotImplementedError
    (as 69 of 6,000 fuzzed files did in review), not BadZipFile."""
    b = bytearray(body)
    b[b.find(b"PK\x01\x02") + 6] = 130
    return bytes(b)


def with_part(body, name, data, main_type=None):
    """A copy of a .docx with one more part, and its main part's content type changed when main_type is given."""
    src, out = zipfile.ZipFile(io.BytesIO(body)), io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for info in src.infolist():
            part = src.read(info)
            if main_type and info.filename == "[Content_Types].xml":
                part = part.replace(D.DOCX_MAIN.encode(), main_type.encode())
            z.writestr(info, part)
        if name:
            z.writestr(name, data)
    return out.getvalue()


def make_docx(blocks, char_style=None, wrap_in_sdt=None):
    """A .docx made here. blocks: ("p", [runs]) or ("table", [[cell text, ...], ...]); a run is a text or
    (text, {"strike", "dstrike", "u": "single"/"none", "strike_off", "ins", "del", "link", "style"}).
    char_style: (name, {"strike": True} / {"u": "single"}) adds a character style.
    wrap_in_sdt: (table index, "row" or "cell"): put that table's second row, or its first row's second cell, in a
    content control (w:sdt/w:sdtContent)."""
    import docx
    from docx.enum.style import WD_STYLE_TYPE
    from docx.oxml import OxmlElement
    from docx.oxml.ns import qn

    document = docx.Document()
    if char_style:
        st = document.styles.add_style(char_style[0], WD_STYLE_TYPE.CHARACTER)
        st.font.strike = char_style[1].get("strike")
        st.font.underline = bool(char_style[1].get("u"))
    for kind, body in blocks:
        if kind == "table":
            table = document.add_table(rows=len(body), cols=len(body[0]))
            for r, row in enumerate(body):
                for c, text in enumerate(row):
                    table.cell(r, c).text = text
            continue
        p = document.add_paragraph()
        for run in body:
            text, fmt = (run, {}) if isinstance(run, str) else run
            r = p.add_run(text)
            if fmt.get("style"):
                r.style = document.styles[fmt["style"]]
            rpr = r._r.get_or_add_rPr()
            for key in ("strike", "dstrike"):
                if fmt.get(key):
                    rpr.append(OxmlElement(f"w:{key}"))
            if fmt.get("strike_off"):
                el = OxmlElement("w:strike")
                el.set(qn("w:val"), "0")
                rpr.append(el)
            if fmt.get("u"):
                el = OxmlElement("w:u")
                el.set(qn("w:val"), fmt["u"])
                rpr.append(el)
            wrap = "w:del" if fmt.get("del") else "w:ins" if fmt.get("ins") else "w:hyperlink" if fmt.get("link") else None
            if wrap:
                if wrap == "w:del":  # deleted text is w:delText, not w:t
                    t = r._r.find(qn("w:t"))
                    t.tag = qn("w:delText")
                outer = OxmlElement(wrap)
                if wrap != "w:hyperlink":
                    outer.set(qn("w:id"), "1")
                    outer.set(qn("w:author"), "Clerk")
                r._r.addprevious(outer)
                outer.append(r._r)
    if wrap_in_sdt:
        tbl = document.tables[wrap_in_sdt[0]]._tbl
        target = tbl.findall(qn("w:tr"))[1] if wrap_in_sdt[1] == "row" else tbl.findall(qn("w:tr"))[0].findall(qn("w:tc"))[1]
        sdt, content = OxmlElement("w:sdt"), OxmlElement("w:sdtContent")
        sdt.append(content)
        target.addprevious(sdt)
        content.append(target)
    buf = io.BytesIO()
    document.save(buf)
    return buf.getvalue()


class Sniff(unittest.TestCase):
    def test_a_docx_by_its_bytes(self):
        self.assertEqual(D.sniff_word(make_docx([("p", ["Ley"])])), "docx")

    def test_old_word_by_its_bytes(self):
        self.assertEqual(D.sniff_word(OLE2), "doc")
        self.assertEqual(D.sniff_word(ENCRYPTED), "encrypted")  # a password-protected Word file

    def test_a_damaged_zip_is_neither_and_doesnt_raise(self):
        self.assertIsNone(D.sniff_word(damaged(make_docx([("p", ["Ley"])]))))

    def test_anything_else_is_neither(self):
        other_zip = io.BytesIO()
        with zipfile.ZipFile(other_zip, "w") as z:
            z.writestr("xl/workbook.xml", "<workbook/>")  # a ZIP, but not a Word file
        for body in (other_zip.getvalue(), b"PK\x03\x04broken", b"<html>Error</html>", b"%PDF-1.4", b""):
            self.assertIsNone(D.sniff_word(body), body[:10])


class Read(unittest.TestCase):
    def text(self, blocks, **kw):
        got = D.read_docx(make_docx(blocks, **kw))
        return got["text"], dict(got["marks"])

    def test_paragraphs_and_tables_in_document_order(self):
        text, marks = self.text([("p", ["Sección 1.- Se enmienda"]), ("table", [["Año", "Cantidad"], ["2025", "$1,000"]]),
                                 ("p", ["Sección 2.- Vigencia"])])
        self.assertEqual(text, "Sección 1.- Se enmienda\nAño | Cantidad\n2025 | $1,000\nSección 2.- Vigencia")
        self.assertEqual(marks, {})

    def test_struck_and_underlined_runs_are_marked_inline(self):
        text, marks = self.text([("p", ["al momento de ", ("radicar", {"strike": True}), " ",
                                        ("presentar", {"u": "single"}), " la solicitud"])])
        self.assertEqual(text, "al momento de [struck: radicar] [underlined: presentar] la solicitud")
        self.assertEqual(marks, {"struck": 1, "underlined": 1})

    def test_neighbouring_runs_with_one_mark_are_one_span_with_spaces_outside(self):
        text, _ = self.text([("p", ["el Secretario ", ("podrá", {"strike": True}), " ", ("exigir ", {"strike": True}),
                                    ("exigirá,", {"u": "double"}), " como"])])
        self.assertEqual(text, "el Secretario [struck: podrá exigir] [underlined: exigirá,] como")

    def test_double_strike_counts_and_switched_off_marks_dont(self):
        text, marks = self.text([("p", [("uno", {"dstrike": True}), " ", ("dos", {"strike_off": True}), " ",
                                        ("tres", {"u": "none"})])])
        self.assertEqual(text, "[struck: uno] dos tres")
        self.assertEqual(marks, {"struck": 1})

    def test_a_mark_set_by_a_character_style(self):
        text, _ = self.text([("p", ["la ", ("ley", {"style": "Tachado"})])], char_style=("Tachado", {"strike": True}))
        self.assertEqual(text, "la [struck: ley]")

    def test_a_hyperlinks_underline_isnt_marked(self):
        text, marks = self.text([("p", ["Véase ", ("www.oslpr.org", {"link": True, "style": "Hyperlink"})])],
                                char_style=("Hyperlink", {"u": "single"}))
        self.assertEqual((text, marks), ("Véase www.oslpr.org", {}))
        # a field-code link: the Hyperlink style with no w:hyperlink around it
        text, _ = self.text([("p", ["Véase ", ("www.oslpr.org", {"style": "Hyperlink"})])],
                            char_style=("Hyperlink", {"u": "single"}))
        self.assertEqual(text, "Véase www.oslpr.org")

    def test_underline_set_on_a_links_own_words_is_marked(self):
        text, _ = self.text([("p", ["Véase ", ("www.oslpr.org", {"link": True, "u": "single"})])])
        self.assertEqual(text, "Véase [underlined: www.oslpr.org]")

    def test_rows_and_cells_in_a_content_control_are_read(self):
        rows = [["A1", "B1"], ["A2", "B2"]]
        for where in ("row", "cell"):
            text, _ = self.text([("table", rows)], wrap_in_sdt=(0, where))
            self.assertEqual(text, "A1 | B1\nA2 | B2", where)

    def test_a_docm_or_template_is_read_like_a_docx(self):
        body = make_docx([("p", ["la ", ("ley", {"strike": True})])])
        for main, kind in D.SAME_BODY_MAIN.items():
            got = D.read_docx(with_part(body, None, None, main_type=main))
            self.assertEqual((got.get("text"), got.get("kind")), ("la [struck: ley]", kind), got)
        self.assertEqual(D.read_docx(body)["kind"], "docx")

    def test_many_runs_in_one_paragraph_are_quick(self):
        import time
        start = time.monotonic()
        text, marks = self.text([("p", [("x", {"strike": True})] * 20000)])
        self.assertEqual((text, marks), ("[struck: " + "x" * 20000 + "]", {"struck": 1}))
        self.assertLess(time.monotonic() - start, 30)

    def test_tracked_changes_are_marked_deleted_and_inserted(self):
        text, marks = self.text([("p", ["el ", ("término", {"del": True}), " ", ("plazo", {"ins": True}), " ",
                                        ("de treinta", {"ins": True, "u": "single"}), " días"])])
        self.assertEqual(text, "el [deleted: término] [inserted: plazo] [inserted, underlined: de treinta] días")
        self.assertEqual(marks, {"deleted": 1, "inserted": 2, "underlined": 1})

    def test_a_broken_file_is_an_error_not_a_crash(self):
        self.assertIn("error", D.read_docx(b"PK\x03\x04broken"))

    def test_a_file_that_unpacks_over_the_limit_isnt_read(self):
        body = make_docx([("p", ["Ley"])])
        total = sum(i.file_size for i in zipfile.ZipFile(io.BytesIO(body)).infolist())
        with mock.patch.object(D, "MAX_UNPACKED_BYTES", total + 100):
            self.assertIn("text", D.read_docx(body))
            # a big part other than the body counts too (python-docx parses headers, footnotes, ...)
            big = with_part(body, "word/header9.xml", b"<w:hdr/>" + b" " * 1000)
            self.assertIn("over govbot's limit", D.read_docx(big)["error"])


class Header(unittest.TestCase):
    def test_the_header_names_python_docx_and_its_version(self):
        from importlib import metadata
        tool, version = extractor_for(DOCX_TYPE, "python-docx")
        self.assertEqual(tool, "python-docx")
        self.assertTrue(version.startswith(f"python-docx {metadata.version('python-docx')}, lxml "), version)
        self.assertEqual(extractor_for("", "python-docx"), (tool, version))  # a Word link known by its name only
        self.assertIsNone(extractor_for(DOCX_TYPE))  # its media type says "xml": ElementTree is never claimed
        self.assertTrue(header_lines(DOCX_TYPE, "python-docx").startswith("Extracted With: python-docx\n"))

    def test_the_markup_line_starts_like_the_pdf_one(self):
        from collections import Counter
        line = D.markup_header_line(Counter({"struck": 11, "underlined": 14}))
        self.assertTrue(line.startswith("Visual Markup Detected: true -- marked inline"), line)  # the builder reads this
        self.assertIn("11 struck, 14 underlined span(s)", line)


class Response:
    def __init__(self, content):
        self.content = content
        self.headers = {"Content-Type": "application/octet-stream"}  # what PR's server sends after its redirect


def no_download(*a, **k):
    raise AssertionError(f"downloaded {a}")


class ExtractWord(unittest.TestCase):
    """extract_bill_text_from_metadata on one bill, the site stubbed with made-up bytes."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        T.reset_error_tracking()
        self.asked = []

    def tearDown(self):
        self.tmp.cleanup()

    def run_bill(self, versions, site, pdf=no_download, html=no_download):
        md = self.dir / "metadata.json"
        md.write_text(json.dumps({"identifier": "PC 28", "versions": [
            {"note": n, "date": "2025-01-02", "links": links} for n, links in versions.items()]}))
        (self.dir / "files").mkdir(exist_ok=True)

        def download(url, **k):
            self.asked.append(url)
            return Response(site[url]) if url in site else None
        with mock.patch.object(T, "download_with_retry", download), mock.patch.object(T, "extract_pdf", pdf), \
                mock.patch.object(T, "download_bill_text", no_download), \
                mock.patch.object(T, "download_html_content", html):
            return T.extract_bill_text_from_metadata(md, self.dir / "files")

    def test_a_word_only_docx_is_read_and_kept_byte_for_byte(self):
        body = make_docx([("p", ["Para enmendar el Artículo 3 al momento de ", ("radicar", {"strike": True}), " ",
                                 ("presentar", {"u": "single"}), " la solicitud."])])
        self.assertEqual(self.run_bill({"Entirillado Electrónico": [DOCX]}, {DOCX["url"]: body}), (True, None))
        original = self.dir / "files" / "PC0028-ee_Entirillado_Electrónico.docx"
        self.assertEqual(original.read_bytes(), body)  # the original, as the server sent it
        saved = (self.dir / "files" / "PC0028-ee_Entirillado_Electrónico_extracted.txt").read_text()
        head, _, words = saved.partition("=" * 80)
        self.assertIn(f"Media Type: {DOCX_TYPE}\n", head)
        self.assertIn("Extracted With: python-docx\nExtractor Version: python-docx ", head)
        self.assertIn("Visual Markup Detected: true -- marked inline", head)
        self.assertIn("[struck: radicar] [underlined: presentar]", words)

    def test_a_docx_known_only_by_its_name(self):
        body = make_docx([("p", ["Informe positivo"])])
        self.assertEqual(self.run_bill({"1er Informe": [DOCX_BY_NAME]}, {DOCX_BY_NAME["url"]: body}), (True, None))
        saved = next((self.dir / "files").glob("*_extracted.txt")).read_text()
        self.assertIn("Extracted With: python-docx", saved)
        self.assertNotIn("Visual Markup Detected", saved)  # nothing marked: nothing claimed

    def test_an_old_doc_link_is_never_downloaded(self):
        self.assertEqual(self.run_bill({"Radicado": [DOC]}, {}), (False, "word_not_read"))
        self.assertEqual(self.asked, [])

    def test_old_word_bytes_behind_a_docx_link_say_so_and_arent_saved(self):
        self.assertEqual(self.run_bill({"Radicado": [DOCX]}, {DOCX["url"]: OLE2}), (False, "word_old_format"))
        self.assertEqual(list((self.dir / "files").iterdir()), [])

    def test_a_password_protected_word_file_says_so_and_isnt_saved(self):
        self.assertEqual(self.run_bill({"Radicado": [DOCX]}, {DOCX["url"]: ENCRYPTED}), (False, "word_encrypted"))
        self.assertEqual(list((self.dir / "files").iterdir()), [])

    def test_a_damaged_file_fails_only_its_own_version(self):
        urls = [f"https://sutra.oslpr.org/SutraFilesGen/1/PC0028-{n}.docx" for n in ("a", "b", "c")]
        site = {urls[0]: make_docx([("p", ["Texto uno"])]), urls[1]: damaged(make_docx([("p", ["Texto dos"])])),
                urls[2]: make_docx([("p", ["Texto tres"])])}
        got = self.run_bill({n: [{"url": u, "media_type": DOCX_TYPE}] for n, u in zip(("Uno", "Dos", "Tres"), urls)}, site)
        self.assertEqual(got, (True, None))
        self.assertEqual(self.asked, urls)  # the third version was still fetched
        self.assertEqual(len(list((self.dir / "files").glob("*_extracted.txt"))), 2)
        self.assertEqual(self.run_bill({"Dos": [{"url": urls[1], "media_type": DOCX_TYPE}]}, site),
                         (False, "parsing_failed"))

    def test_a_docm_behind_a_docx_link_is_read(self):
        body = with_part(make_docx([("p", ["Texto del proyecto"])]), None, None,
                         main_type="application/vnd.ms-word.document.macroEnabled.main+xml")
        self.assertEqual(self.run_bill({"Radicado": [DOCX]}, {DOCX["url"]: body}), (True, None))
        self.assertEqual((self.dir / "files" / "PC0028-ee_Radicado.docx").read_bytes(), body)  # kept as sent

    def test_a_file_that_isnt_word_is_parsing_failed(self):
        self.assertEqual(self.run_bill({"Radicado": [DOCX]}, {DOCX["url"]: b"<html>Error</html>"}),
                         (False, "parsing_failed"))
        self.assertEqual(list((self.dir / "files").iterdir()), [])

    def test_a_failed_download_is_download_failed(self):
        self.assertEqual(self.run_bill({"Radicado": [DOCX]}, {}), (False, "download_failed"))

    def test_a_doc_and_a_docx_version(self):
        body = make_docx([("p", ["Texto"])])
        self.assertEqual(self.run_bill({"Radicado": [DOC], "Entirillado": [DOCX]}, {DOCX["url"]: body}), (True, None))
        self.assertEqual(self.asked, [DOCX["url"]])

    def test_a_pdf_beside_the_docx_is_read_and_the_docx_isnt_downloaded(self):
        pdf = lambda url, _: {"raw_bytes": b"%PDF", "text": "Ley", "has_visual_markup": False, "tool": "pdfplumber",
                              "large": None}
        self.assertEqual(self.run_bill({"Radicado": [DOCX, PDF]}, {}, pdf=pdf), (True, None))
        self.assertEqual(self.asked, [])
        self.assertEqual(sorted(p.name for p in (self.dir / "files").iterdir()),
                         ["PC0595_Radicado.pdf", "PC0595_Radicado_extracted.txt"])

    def test_html_beside_the_docx_is_read(self):
        page = b"<html><body><p>" + b"Sec. 1. The bill's own words. " * 10 + b"</p></body></html>"
        self.assertEqual(self.run_bill({"Printer's No. 1": [DOCX, HTML]}, {}, html=lambda url, *a: page), (True, None))
        self.assertEqual(self.asked, [])

    def test_the_docx_when_the_pdf_fails(self):
        body = make_docx([("p", ["Texto del proyecto"])])
        got = self.run_bill({"Radicado": [PDF, DOCX]}, {DOCX["url"]: body}, pdf=lambda url, _: None)
        self.assertEqual(got, (True, None))
        self.assertEqual(self.asked, [DOCX["url"]])

    def test_preference_and_where_a_docx_is_saved(self):
        self.assertEqual(T.version_candidates([DOCX, DOC, PDF, HTML]),
                         [(HTML["url"], "text/html"), (PDF["url"], "application/pdf"), (DOCX["url"], DOCX_TYPE)])
        self.assertEqual(T.version_candidates([DOC]), [])
        ext, fn, tn, _ = T.candidate_paths("https://sutra.oslpr.org/SutraFiles/anejos/PC0595-inf.DOCX", "", "1er Informe", self.dir)
        self.assertEqual((ext, fn, tn), ("docx", "PC0595-inf_1er_Informe.DOCX", "PC0595-inf_1er_Informe_extracted.txt"))

    def test_a_docx_version_not_held_is_one_a_rebuild_sends_back_to_extract(self):
        md = self.dir / "metadata.json"
        md.write_text(json.dumps({"versions": [{"note": "Radicado", "links": [DOC]}, {"note": "Entirillado", "links": [DOCX]}]}))
        self.assertEqual(T.versions_not_held(md, self.dir / "files"), ["Entirillado"])  # not the .doc: not read yet


if __name__ == "__main__":
    unittest.main()
