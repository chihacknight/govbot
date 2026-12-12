import io
from typing import Optional, Tuple

# A PDF over either limit gets a lighter read (_extract_large_text): text page by page with one tool, and no
# check for struck-through words (that check compares every ruled line with every character, page by page).
# Why: on 2026-12-12 one MA document, a pension board's fiscal-year report of tables (HD5904), took govbot
# extract to 6.3 GB in 12 minutes on the home runner before it was stopped. A capped document says so in its
# text's header (large_header_line), and the substance builder turns that into a caveat.
MAX_FULL_READ_PAGES = 300
MAX_FULL_READ_BYTES = 20_000_000
LARGE_HEADER = "Large Document"


def _closing_pages(pdf):
    """pdfplumber's pages one at a time, each closed once the loop moves on (or stops): a page keeps its parsed
    layout until closed, so reading `pdf.pages` straight through holds every page's at once (MA's 6.3 GB)."""
    for page in pdf.pages:
        try:
            yield page
        finally:
            page.close()


def _extract_pages_text(pdf_bytes: bytes) -> Tuple[Optional[str], Optional[str]]:
    """Try pdfplumber, then PyPDF2, then PyMuPDF (fitz), in order of preference.

    Returns (text, the tool that returned it), or (None, None) when none did.
    """
    import io

    try:
        import pdfplumber

        with pdfplumber.open(io.BytesIO(pdf_bytes)) as pdf:
            text_parts = [p.extract_text() for p in _closing_pages(pdf)]
            text = "\n\n".join(t for t in text_parts if t)
            if text:
                print(f"   ✅ Successfully extracted PDF text using pdfplumber")
                return text, "pdfplumber"
    except ImportError:
        pass
    except Exception as e:
        print(f"   ⚠️ pdfplumber failed: {e}")

    try:
        import PyPDF2

        reader = PyPDF2.PdfReader(io.BytesIO(pdf_bytes))
        text_parts = [p.extract_text() for p in reader.pages]
        text = "\n\n".join(t for t in text_parts if t)
        if text:
            print(f"   ✅ Successfully extracted PDF text using PyPDF2")
            return text, "PyPDF2"
    except ImportError:
        pass
    except Exception as e:
        print(f"   ⚠️ PyPDF2 failed: {e}")

    try:
        import fitz  # PyMuPDF

        doc = fitz.open(stream=io.BytesIO(pdf_bytes), filetype="pdf")
        text_parts = [page.get_text() for page in doc]
        doc.close()
        text = "\n\n".join(t for t in text_parts if t)
        if text:
            print(f"   ✅ Successfully extracted PDF text using PyMuPDF")
            return text, "PyMuPDF"
    except ImportError:
        pass
    except Exception as e:
        print(f"   ⚠️ PyMuPDF failed: {e}")

    return None, None


def _has_visual_markup(pdf_bytes: bytes) -> bool:
    """
    Cheap, deterministic check for whether a PDF likely contains redline markup
    (strikethrough/underline showing deleted/added legislative text) -- the
    common convention for amendment bills.

    Rather than trying to infer strikethrough from font names, character
    spacing, or color (unreliable -- most bill-drafting software doesn't
    encode it that way, and the heuristic caught as much normal formatting
    as real strikethroughs), this looks for what a real strikethrough
    actually is in most legislative PDFs: a short horizontal vector line or
    rectangle drawn over a line of text. Checks pdfplumber's `lines`/`rects`
    for any object that's mostly horizontal (much wider than tall) and
    vertically overlaps a text character's line -- a hallmark of an
    intentionally-drawn strike mark rather than a table border or page
    decoration (which tend to span a full column width or be vertical).

    This is a signal for routing (does this document need full-fidelity
    handling, e.g. handing the raw PDF to a vision-capable model, instead of
    plain text extraction), not an attempt to reconstruct the struck text
    itself.
    """
    import io

    try:
        import pdfplumber
    except ImportError:
        return False

    try:
        with pdfplumber.open(io.BytesIO(pdf_bytes)) as pdf:
            for page in _closing_pages(pdf):
                chars = page.chars
                if not chars:
                    continue

                candidates = list(page.lines) + list(page.rects)
                if not candidates:
                    continue

                for obj in candidates:
                    width = obj["x1"] - obj["x0"]
                    height = obj.get("y1", obj.get("bottom", 0)) - obj.get(
                        "y0", obj.get("top", 0)
                    )
                    height = abs(height)
                    if width < 3 or width < height * 3:
                        # Not a short, wide, mostly-horizontal mark.
                        continue

                    obj_top = min(obj.get("top", 0), obj.get("bottom", 0))
                    obj_bottom = max(obj.get("top", 0), obj.get("bottom", 0))

                    for char in chars:
                        if char["x0"] >= obj["x1"] or char["x1"] <= obj["x0"]:
                            continue  # No horizontal overlap
                        # Covers both strikethrough (mark through the middle
                        # of the character) and underline (mark at the
                        # bottom edge) -- both matter equally here, since
                        # either indicates redline markup (added/deleted
                        # text) rather than a table border or page rule,
                        # which wouldn't line up with a character's height
                        # at all.
                        pad = 2
                        if (char["top"] - pad) <= obj_bottom and obj_top <= (
                            char["bottom"] + pad
                        ):
                            return True
    except Exception as e:
        print(f"   ⚠️ Visual markup check failed: {e}")
        return False

    return False


def _page_count(pdf_bytes: bytes) -> Optional[int]:
    """The number of pages, without reading any page's content; None if it can't be told."""
    try:
        import fitz  # PyMuPDF

        with fitz.open(stream=pdf_bytes, filetype="pdf") as doc:
            return doc.page_count
    except ImportError:
        pass
    except Exception:
        return None
    try:
        import pdfplumber

        with pdfplumber.open(io.BytesIO(pdf_bytes)) as pdf:
            return len(pdf.pages)
    except Exception:
        return None


def _extract_large_text(pdf_bytes: bytes) -> Tuple[Optional[str], Optional[str]]:
    """Text of a PDF over the full-read limits, one page at a time: PyMuPDF (fast, frees each page),
    else pdfplumber with each page closed. (text, tool), or (None, None)."""
    try:
        import fitz  # PyMuPDF

        with fitz.open(stream=pdf_bytes, filetype="pdf") as doc:
            text = "\n\n".join(t for t in (page.get_text() for page in doc) if t)
        if text:
            print(f"   ✅ Extracted large PDF's text using PyMuPDF")
            return text, "PyMuPDF"
    except ImportError:
        pass
    except Exception as e:
        print(f"   ⚠️ PyMuPDF failed: {e}")
    try:
        import pdfplumber

        with pdfplumber.open(io.BytesIO(pdf_bytes)) as pdf:
            text = "\n\n".join(t for t in (p.extract_text() for p in _closing_pages(pdf)) if t)
        if text:
            print(f"   ✅ Extracted large PDF's text using pdfplumber")
            return text, "pdfplumber"
    except ImportError:
        pass
    except Exception as e:
        print(f"   ⚠️ pdfplumber failed: {e}")
    return None, None


def large_header_line(large: dict) -> str:
    """The *_extracted.txt header line for a document read the light way (the substance builder reads it)."""
    pages = large.get("pages")
    return (f"{LARGE_HEADER}: {pages if pages is not None else 'unknown'} pages, {large['bytes']} bytes -- over "
            f"govbot's full-read limit ({MAX_FULL_READ_PAGES} pages or {MAX_FULL_READ_BYTES} bytes): text read page "
            f"by page with one tool; not checked for struck-through (deleted) words.\n")


def extract_pdf(url: str, download_with_retry_func) -> Optional[dict]:
    """
    Download and extract a PDF bill document in one pass.

    Returns a dict with:
      - raw_bytes: the genuine, unmodified PDF bytes as downloaded (for
        storage, and for handing off to a vision-capable model later)
      - text: plain extracted text (no section-splitting -- one clean
        read), or None if the PDF downloaded fine but no library could
        pull text out of it (most commonly: a scanned/image-only PDF
        with no embedded text layer -- these three libraries don't do
        OCR, so there's genuinely nothing more to try)
      - tool: the library that returned the text ("pdfplumber", "PyPDF2"
        or "PyMuPDF"), or None when there's no text
      - has_visual_markup: cheap geometry-based signal for whether this
        document likely contains redline (strikethrough/underline) markup
        that plain text extraction can't faithfully represent (always False
        for a large document: the check isn't run)
      - large: None, or {"pages", "bytes"} when the document is over
        MAX_FULL_READ_PAGES or MAX_FULL_READ_BYTES and got the lighter read
        (_extract_large_text, no markup check); large_header_line says so

    Returns None only if the download itself failed -- distinct from a
    successful download with unparseable content (see "text" above),
    since callers need to tell those apart to record an accurate failure
    reason instead of a generic "download failed".
    """
    response = download_with_retry_func(url, max_retries=3, delay=1.0)
    if not response:
        return None

    raw_bytes = response.content
    pages = _page_count(raw_bytes)
    large = None
    if len(raw_bytes) > MAX_FULL_READ_BYTES or (pages or 0) > MAX_FULL_READ_PAGES:
        large = {"pages": pages, "bytes": len(raw_bytes)}
        print(f"   📚 Large PDF ({pages} pages, {len(raw_bytes)} bytes): text page by page with one tool, "
              f"no check for struck-through words")
        text, tool = _extract_large_text(raw_bytes)
        markup = False
    else:
        text, tool = _extract_pages_text(raw_bytes)
        markup = _has_visual_markup(raw_bytes)
    if not text:
        print(f"   ⚠️ No PDF parsing libraries available or all failed")

    return {
        "raw_bytes": raw_bytes,
        "text": text,
        "tool": tool,
        "has_visual_markup": markup,
        "large": large,
    }
