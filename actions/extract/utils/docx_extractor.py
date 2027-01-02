"""Read a Word (.docx) version's text with python-docx, keeping its redline visible.

Puerto Rico posts most bill versions only as Word files, and its marked-up reprints ("Entirillado") show what a bill
changes by run formatting: struck-through words are deleted, underlined words added. Plain text would lose that, so
the reader writes marked runs inline, in brackets that are govbot's, not the state's:

    [struck: ...]       struck-through (single or double strike)
    [underlined: ...]   underlined (any underline style but "none")
    [deleted: ...]      a tracked deletion (w:del, w:moveFrom)
    [inserted: ...]     a tracked insertion (w:ins, w:moveTo)

A run with more than one names them all, in that order ("[deleted, struck: ...]"). The marks name the formatting,
not its meaning: underline means "added" in a marked-up reprint, but elsewhere it can be plain emphasis, and the
reader can't tell which. Tracked changes do mean deleted / inserted. Underline that comes only from a hyperlink is
the link's look and isn't marked.

What is read: the body's paragraphs and tables in document order, with text boxes after the paragraph that holds
them. A table is one line per row, its cells split by " | ". Not read: headers, footers, footnotes, endnotes,
comments and images. Strike and underline are taken from the run's own formatting, else its character style, else
its paragraph's style, else the document's defaults (the first that says).

The server may send any content type (PR's sends application/octet-stream after a redirect), so what a file is comes
from its first bytes (sniff_word), not its label.
"""

import io
import zipfile
from collections import Counter
from typing import Optional

OLE2_MAGIC = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"  # old binary Office files, .doc among them
ZIP_MAGIC = b"PK\x03\x04"
MARK_ORDER = ("deleted", "inserted", "struck", "underlined")
# The body's XML unpacked, at most (PR's are about 0.1 MB): a larger one isn't read, so a file that unpacks to
# gigabytes can't take the runner's memory (the PDF path has its own limits, pdf_extractor.MAX_FULL_READ_BYTES)
MAX_BODY_XML_BYTES = 100_000_000

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"


def _q(tag: str) -> str:
    prefix, name = tag.split(":")
    return "{%s}%s" % ({"w": W, "mc": MC}[prefix], name)


def sniff_word(content: bytes) -> Optional[str]:
    """'docx' for a ZIP holding word/document.xml, 'doc' for old binary Word (OLE2, first bytes D0 CF 11 E0),
    else None (e.g. an HTML error page sent for the link)."""
    if content[:8] == OLE2_MAGIC:
        return "doc"
    if content[:4] == ZIP_MAGIC:
        try:
            with zipfile.ZipFile(io.BytesIO(content)) as z:
                return "docx" if "word/document.xml" in z.namelist() else None
        except zipfile.BadZipFile:
            return None
    return None


def _flag(rpr, tag: str) -> Optional[bool]:
    """True/False when this rPr sets strike (w:strike, w:dstrike) or underline (w:u); None when it doesn't say."""
    if rpr is None:
        return None
    el = rpr.find(_q(tag))
    if el is None:
        return None
    val = (el.get(_q("w:val")) or "").lower()
    if tag == "w:u":
        return val != "none"
    return val not in ("0", "false", "off")


class _Styles:
    """Strike and underline from styles: a style's own rPr, else the one it's based on."""

    def __init__(self, document):
        self.by_id = {}
        self.default_para = None
        root = document.styles.element
        for st in root.findall(_q("w:style")):
            sid = st.get(_q("w:styleId"))
            based = st.find(_q("w:basedOn"))
            self.by_id[sid] = (st.find(_q("w:rPr")), based.get(_q("w:val")) if based is not None else None)
            if st.get(_q("w:type")) == "paragraph" and (st.get(_q("w:default")) or "").lower() in ("1", "true", "on"):
                self.default_para = sid
        dd = root.find(_q("w:docDefaults"))
        rpd = dd.find(_q("w:rPrDefault")) if dd is not None else None
        self.defaults = rpd.find(_q("w:rPr")) if rpd is not None else None

    def flag(self, style_id, tag):
        seen = set()
        while style_id and style_id not in seen and style_id in self.by_id:
            seen.add(style_id)
            rpr, based = self.by_id[style_id]
            got = _flag(rpr, tag)
            if got is not None:
                return got
            style_id = based
        return None


def _val(parent, tag):
    el = parent.find(_q(tag)) if parent is not None else None
    return el.get(_q("w:val")) if el is not None else None


class _Reader:
    def __init__(self, document):
        self.styles = _Styles(document)
        self.marks = Counter()

    # blocks: paragraphs and tables, in document order --------------------------------------------------------------
    def blocks(self, parent):
        """The lines of a body, cell or text box."""
        lines = []
        for child in parent:
            if child.tag == _q("w:p"):
                lines.extend(self.paragraph(child))
            elif child.tag == _q("w:tbl"):
                lines.extend(self.table(child))
            elif child.tag == _q("w:sdt"):  # a content control: its paragraphs in place
                content = child.find(_q("w:sdtContent"))
                lines.extend(self.blocks(content) if content is not None else [])
            elif child.tag == _q("w:customXml"):
                lines.extend(self.blocks(child))
        return lines

    def table(self, tbl):
        rows = []
        for tr in tbl.findall(_q("w:tr")):
            cells = []
            for tc in tr.findall(_q("w:tc")):
                cells.append(" ".join(x for x in (l.strip() for l in self.blocks(tc)) if x))
            rows.append(" | ".join(cells))
        return rows

    # a paragraph: its runs, with marks ------------------------------------------------------------------------------
    def paragraph(self, p):
        pstyle = _val(p.find(_q("w:pPr")), "w:pStyle") or self.styles.default_para
        segs, boxes = [], []
        self._inline(p, pstyle, frozenset(), False, segs, boxes)
        return [self._render(segs)] + boxes

    def _inline(self, el, pstyle, tracked, in_link, segs, boxes):
        for child in el:
            tag = child.tag
            if tag == _q("w:r"):
                self._run(child, pstyle, tracked, in_link, segs, boxes)
            elif tag in (_q("w:pPr"), _q("w:rPr")):
                continue
            elif tag in (_q("w:del"), _q("w:moveFrom")):
                self._inline(child, pstyle, tracked | {"deleted"}, in_link, segs, boxes)
            elif tag in (_q("w:ins"), _q("w:moveTo")):
                self._inline(child, pstyle, tracked | {"inserted"}, in_link, segs, boxes)
            elif tag == _q("w:hyperlink"):
                self._inline(child, pstyle, tracked, True, segs, boxes)
            elif tag == _q("mc:AlternateContent"):
                choice = child.find(_q("mc:Choice"))  # the fallback repeats it
                if choice is not None:
                    self._inline(choice, pstyle, tracked, in_link, segs, boxes)
            elif tag.startswith("{%s}" % W) or tag.startswith("{%s}" % MC):
                self._inline(child, pstyle, tracked, in_link, segs, boxes)  # smartTag, sdt, fldSimple, customXml, ...

    def _run(self, r, pstyle, tracked, in_link, segs, boxes):
        rpr = r.find(_q("w:rPr"))
        rstyle = _val(rpr, "w:rStyle")

        def resolved(tag):
            for got in (_flag(rpr, tag), self.styles.flag(rstyle, tag), self.styles.flag(pstyle, tag),
                        _flag(self.styles.defaults, tag)):
                if got is not None:
                    return got
            return False

        marks = set(tracked)
        if resolved("w:strike") or resolved("w:dstrike"):
            marks.add("struck")
        if resolved("w:u") and not in_link:
            marks.add("underlined")
        parts = []
        for c in r:
            tag = c.tag
            if tag in (_q("w:t"), _q("w:delText")):
                parts.append(c.text or "")
            elif tag == _q("w:tab"):
                parts.append("\t")
            elif tag in (_q("w:br"), _q("w:cr")):
                parts.append("\n")
            elif tag == _q("w:noBreakHyphen"):
                parts.append("-")
            elif tag in (_q("w:drawing"), _q("w:pict"), _q("mc:AlternateContent")):
                for box in self._text_boxes(c):
                    boxes.extend(self.blocks(box))
        text = "".join(parts)
        if text:
            segs.append((text, tuple(m for m in MARK_ORDER if m in marks)))

    def _text_boxes(self, el):
        """w:txbxContent under a drawing, skipping mc:Fallback (a copy of the mc:Choice)."""
        out = []
        for child in el:
            if child.tag == _q("mc:Fallback"):
                continue
            if child.tag == _q("w:txbxContent"):
                out.append(child)
            else:
                out.extend(self._text_boxes(child))
        return out

    def _render(self, segs):
        merged = []
        for text, marks in segs:  # neighbouring runs with the same marks are one span...
            if merged and merged[-1][1] == marks:
                merged[-1] = (merged[-1][0] + text, marks)
            elif (len(merged) >= 2 and marks and merged[-2][1] == marks and not merged[-1][1]
                  and not merged[-1][0].strip() and "\n" not in merged[-1][0]):
                # ...also across plain spaces between them ("[struck: podrá exigir]", not two spans)
                gap = merged.pop()[0]
                merged[-1] = (merged[-1][0] + gap + text, marks)
            else:
                merged.append((text, marks))
        out = []
        for text, marks in merged:
            core = text.strip()
            if not marks or not core:
                out.append(text)
                continue
            lead, trail = text[: len(text) - len(text.lstrip())], text[len(text.rstrip()):]
            out.append(f"{lead}[{', '.join(marks)}: {core}]{trail}")
            for m in marks:
                self.marks[m] += 1
        return "".join(out)


def read_docx(content: bytes) -> dict:
    """{'text': str, 'marks': Counter of marked spans by kind} for a .docx, or {'error': why}."""
    try:
        with zipfile.ZipFile(io.BytesIO(content)) as z:
            size = z.getinfo("word/document.xml").file_size
        if size > MAX_BODY_XML_BYTES:
            return {"error": f"the Word file's body unpacks to {size} bytes, over govbot's limit ({MAX_BODY_XML_BYTES})"}
        import docx  # python-docx
        document = docx.Document(io.BytesIO(content))
        reader = _Reader(document)
        lines = reader.blocks(document.element.body)
    except Exception as e:  # a broken or unusual file: the caller records parsing_failed
        return {"error": f"python-docx could not read the file: {type(e).__name__}: {e}"}
    out, blank = [], False
    for l in "\n".join(lines).split("\n"):
        if l.strip():
            out.append(l.rstrip())
            blank = False
        elif not blank and out:  # runs of empty paragraphs are one blank line
            out.append("")
            blank = True
    return {"text": "\n".join(out).strip("\n"), "marks": reader.marks}


def markup_header_line(marks: Counter) -> str:
    """The *_extracted.txt header line for a .docx with marked runs. Starts like the PDF one ('Visual Markup
    Detected: true', which the substance builder reads), and says how they are kept."""
    counts = ", ".join(f"{marks[m]} {m}" for m in MARK_ORDER if marks.get(m))
    return ("Visual Markup Detected: true -- marked inline in the text, not lost: " + counts + " span(s), written "
            "[struck: ...], [underlined: ...], [deleted: ...] (tracked deletion), [inserted: ...] (tracked insertion). "
            "The brackets are govbot's; see the saved original file.\n")


def extract_docx(url: str, download_with_retry_func) -> Optional[dict]:
    """Download a Word version and read it when it is a .docx. None when the download failed; else
    {'raw_bytes', 'format' ('docx', 'doc' or None: see sniff_word), 'text', 'marks', 'error'}. 'text' is None
    unless a .docx was read; 'error' says why a .docx couldn't be."""
    response = download_with_retry_func(url, max_retries=3, delay=1.0)
    if not response:
        return None
    raw = response.content
    fmt = sniff_word(raw)
    got = {"raw_bytes": raw, "format": fmt, "text": None, "marks": Counter(), "error": None}
    if fmt == "docx":
        read = read_docx(raw)
        if "error" in read:
            got["error"] = read["error"]
        elif not read["text"].strip():
            got["error"] = "the Word file has no text in its body"
        else:
            got["text"], got["marks"] = read["text"], read["marks"]
    return got
