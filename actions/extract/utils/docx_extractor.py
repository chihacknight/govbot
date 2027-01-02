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
reader can't tell which. Tracked changes do mean deleted / inserted. The Hyperlink style's underline is the link's
look and isn't marked; an underline set on a link's own words is.

What is read: the body's paragraphs and tables in document order (rows and cells inside content controls too), with
text boxes after the paragraph that holds them. A table is one line per row, its cells split by " | ". Not read:
headers, footers, footnotes, endnotes, comments, images, footnote reference marks, symbol-font characters (w:sym)
and embedded chunks (w:altChunk); hidden text (w:vanish) is read like any other. Strike and underline are taken from
the run's own formatting, else its character style, else its paragraph's style, else the document's defaults (the
first that says; OOXML's "toggle" rules between style levels aren't followed).

The server may send any content type (PR's sends application/octet-stream after a redirect), so what a file is comes
from its first bytes (sniff_word), not its label. A macro-enabled document or a template (.docm, .dotx, .dotm) behind
a .docx link has the same body and is read the same way.
"""

import io
import zipfile
from collections import Counter
from typing import Optional

OLE2_MAGIC = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"  # old binary Office files, .doc among them
ZIP_MAGIC = b"PK\x03\x04"
MARK_ORDER = ("deleted", "inserted", "struck", "underlined")
# All the file's parts unpacked, at most (PR's come to about 0.5 MB): python-docx parses every part the document
# links to (headers, styles, footnotes, ...) and loads images, so a larger file isn't read. zipfile checks each part's
# size and CRC as it unpacks it, so a file can't claim less than it holds. (The PDF path has its own limits,
# pdf_extractor.MAX_FULL_READ_BYTES.)
MAX_UNPACKED_BYTES = 100_000_000

# The main part's content type: a .docx, and the kinds whose body is the same XML (read as a .docx)
DOCX_MAIN = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
SAME_BODY_MAIN = {
    "application/vnd.ms-word.document.macroEnabled.main+xml": "docm",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml": "dotx",
    "application/vnd.ms-word.template.macroEnabledTemplate.main+xml": "dotm",
}

# Why a Word file behind a .docx link isn't read (the bill's reason, in metadata.json; the substance builder says it)
REASON_OLD_FORMAT = "word_old_format"  # an old binary Word file (.doc)
REASON_ENCRYPTED = "word_encrypted"  # a password-protected Word file

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
MC = "http://schemas.openxmlformats.org/markup-compatibility/2006"


def _q(tag: str) -> str:
    prefix, name = tag.split(":")
    return "{%s}%s" % ({"w": W, "mc": MC}[prefix], name)


def sniff_word(content: bytes) -> Optional[str]:
    """'docx' for a ZIP holding word/document.xml; for an OLE2 file (first bytes D0 CF 11 E0) 'encrypted' when it
    holds a password-protected Word file (an "EncryptedPackage" stream), else 'doc' (old binary Word); None for
    anything else (an HTML error page sent for the link, a ZIP that isn't Word or can't be opened)."""
    if content[:8] == OLE2_MAGIC:
        return "encrypted" if "EncryptedPackage".encode("utf-16-le") in content else "doc"
    if content[:4] == ZIP_MAGIC:
        try:
            with zipfile.ZipFile(io.BytesIO(content)) as z:
                return "docx" if "word/document.xml" in z.namelist() else None
        except Exception:  # BadZipFile, and a damaged directory's NotImplementedError, UnicodeDecodeError, ...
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
        self.link_styles = set()  # the Hyperlink character styles (by id or name): their underline is the link's look
        root = document.styles.element
        for st in root.findall(_q("w:style")):
            sid = st.get(_q("w:styleId"))
            name = _val(st, "w:name") or ""
            if {(sid or "").lower(), name.lower()} & {"hyperlink", "followedhyperlink"}:
                self.link_styles.add(sid)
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
        for tr in _through(tbl, _q("w:tr")):
            cells = []
            for tc in _through(tr, _q("w:tc")):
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

        def resolved(tag, styles=True):
            chain = [_flag(rpr, tag)]
            if styles:
                chain += [self.styles.flag(rstyle, tag), self.styles.flag(pstyle, tag), _flag(self.styles.defaults, tag)]
            for got in chain:
                if got is not None:
                    return got
            return False

        marks = set(tracked)
        if resolved("w:strike") or resolved("w:dstrike"):
            marks.add("struck")
        # A link's underline is its look: inside a hyperlink, or from the Hyperlink style (a field-code link), only an
        # underline set on the words themselves is marked
        if resolved("w:u", styles=not in_link and rstyle not in self.styles.link_styles):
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
        merged = []  # [pieces, marks]: pieces joined once at the end (joining as we go is quadratic)
        for text, marks in segs:  # neighbouring runs with the same marks are one span...
            if merged and merged[-1][1] == marks:
                merged[-1][0].append(text)
            elif (len(merged) >= 2 and marks and merged[-2][1] == marks and not merged[-1][1]
                  and not "".join(merged[-1][0]).strip() and "\n" not in "".join(merged[-1][0])):
                # ...also across plain spaces between them ("[struck: podrá exigir]", not two spans)
                gap = merged.pop()[0]
                merged[-1][0].extend(gap + [text])
            else:
                merged.append([[text], marks])
        out = []
        for pieces, marks in merged:
            text = "".join(pieces)
            core = text.strip()
            if not marks or not core:
                out.append(text)
                continue
            lead, trail = text[: len(text) - len(text.lstrip())], text[len(text.rstrip()):]
            out.append(f"{lead}[{', '.join(marks)}: {core}]{trail}")
            for m in marks:
                self.marks[m] += 1
        return "".join(out)


def _through(el, tag):
    """el's children with this tag, also those inside content controls (w:sdt/w:sdtContent) and w:customXml."""
    for child in el:
        if child.tag == tag:
            yield child
        elif child.tag == _q("w:sdt"):
            content = child.find(_q("w:sdtContent"))
            if content is not None:
                yield from _through(content, tag)
        elif child.tag == _q("w:customXml"):
            yield from _through(child, tag)


def _as_docx(content: bytes):
    """(bytes python-docx opens, the kind it was): a .docm/.dotx/.dotm has its main part's content type set to a
    .docx's, in memory only (the saved original is the file as sent); anything else is left as it is."""
    with zipfile.ZipFile(io.BytesIO(content)) as z:
        types = z.read("[Content_Types].xml").decode("utf-8")
        main, kind = next(((t, k) for t, k in SAME_BODY_MAIN.items() if t in types), (None, "docx"))
        if main is None:
            return content, kind
        out = io.BytesIO()
        with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as w:
            for info in z.infolist():
                data = z.read(info)
                if info.filename == "[Content_Types].xml":
                    data = types.replace(main, DOCX_MAIN).encode("utf-8")
                w.writestr(info, data)
        return out.getvalue(), kind


def read_docx(content: bytes) -> dict:
    """{'text': str, 'marks': Counter of marked spans by kind, 'kind': 'docx'/'docm'/'dotx'/'dotm'} for a Word
    file, or {'error': why}."""
    try:
        with zipfile.ZipFile(io.BytesIO(content)) as z:
            size = sum(i.file_size for i in z.infolist())
        if size > MAX_UNPACKED_BYTES:
            return {"error": f"the Word file unpacks to {size} bytes, over govbot's limit ({MAX_UNPACKED_BYTES})"}
        content, kind = _as_docx(content)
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
    return {"text": "\n".join(out).strip("\n"), "marks": reader.marks, "kind": kind}


def markup_header_line(marks: Counter) -> str:
    """The *_extracted.txt header line for a .docx with marked runs. Starts like the PDF one ('Visual Markup
    Detected: true', which the substance builder reads), and says how they are kept."""
    counts = ", ".join(f"{marks[m]} {m}" for m in MARK_ORDER if marks.get(m))
    return ("Visual Markup Detected: true -- marked inline in the text, not lost: " + counts + " span(s), written "
            "[struck: ...], [underlined: ...], [deleted: ...] (tracked deletion), [inserted: ...] (tracked insertion). "
            "The brackets are govbot's; see the saved original file.\n")


def extract_docx(url: str, download_with_retry_func) -> Optional[dict]:
    """Download a Word version and read it when it is a .docx (or the same body as a .docm/.dotx/.dotm). None when
    the download failed; else {'raw_bytes', 'format' (see sniff_word), 'kind', 'text', 'marks', 'reason', 'error'}.
    'text' is None unless it was read; then 'reason' is the bill's reason code (REASON_OLD_FORMAT, REASON_ENCRYPTED,
    or 'parsing_failed' with 'error' saying why)."""
    response = download_with_retry_func(url, max_retries=3, delay=1.0)
    if not response:
        return None
    raw = response.content
    fmt = sniff_word(raw)
    got = {"raw_bytes": raw, "format": fmt, "kind": None, "text": None, "marks": Counter(), "reason": None,
           "error": None}
    if fmt == "doc":
        got["reason"] = REASON_OLD_FORMAT
    elif fmt == "encrypted":
        got["reason"] = REASON_ENCRYPTED
    elif fmt is None:
        got["reason"], got["error"] = "parsing_failed", f"not a Word .docx file (first bytes {raw[:8].hex(' ')})"
    else:
        read = read_docx(raw)
        if "error" in read:
            got["reason"], got["error"] = "parsing_failed", read["error"]
        elif not read["text"].strip():
            got["reason"], got["error"] = "parsing_failed", "the Word file has no text in its body"
        else:
            got["text"], got["marks"], got["kind"] = read["text"], read["marks"], read["kind"]
    return got
