"""Build each bill's substance.jsonl for one session of a state's data repo.

substance.jsonl: what the bill says, split into its parts (titles, summaries, statutes, fiscal notes,
text, and later the topics found in them), one line per part, each saying where it came from and how
far to trust it, or why we don't have it. Line format: schemas/govbot.substance.schema.json.

Reads a data repo as it is today (files/ on main, *_extracted.txt with a govbot header), the source map
(which sources each state publishes) and states.json (which field / document / block of text counts as
which source). Writes one substance.jsonl per bill under <out>/<st>/<session>/<bill>/, plus
<out>/<st>.stats.json, then checks everything it wrote (check.py) and saves the result as
<out>/<st>.checks.json; exits 1 if a check fails. Read-only on the repo.

usage: python3 -I build.py <st> --repo <data repo> --out <dir> [--session S] [--originals-on main|files]
                           [--raw <raw scrape repos>] [--documents <fetched/<repo>.jsonl>] [--limit N]
                           [--rehash-sample N]
  --session:      the session to build; needed only when the repo holds several. One --out per session.
                  The state's settings (states.json) apply to every session; a state with none gets empty
                  settings, and its lines say so (sessions.py).
  --originals-on: the branch of the repo that holds the originals the lines point to (default main;
                  'files' once the lean layout has moved them there).
  --documents:    the archive-document fetch's record for this repo (one line per link tried; the bodies
                  in blobs/<sha256> beside it). Each fetched HTML/XML document becomes a line with its text,
                  read with govbot extract's own HTML/XML functions, pointing at files/documents/<name> (the
                  path extract uses); <out>/<st>.documents.json lists those files, to be added with the
                  lines. Needs BeautifulSoup (extract's environment).
  --rehash-sample: re-hash N of the originals the lines point to, at random, instead of all of them.
For govbot extract's run in CI (fresh repos, two-branch mode):
  --files-root:   read each bill's files/ under this folder instead of the repo (the originals of the bills
                  being built, taken from refs/govbot/files), at the same relative paths.
  --bills:        a file with one bill folder name per line: build only those (with --limit, a sample of them).
  --carry-over:   keep the lines this run can't make again from the bill's current substance.jsonl in the
                  repo, unchanged: the fetched documents' lines when --documents isn't given, and the earlier
                  scrape's lines when --raw isn't given. Without it, a state with an earlier_scrape for the
                  session needs --raw.
  --made-by:      what made the lines, as 'govbot substance builder <commit> (run <url>)'; by default the
                  commit of the folder this program runs from.
Needs jsonschema for the checks.
"""
import csv, hashlib, importlib.util, json, os, platform, re, subprocess, sys, collections, datetime

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sessions

HERE = os.path.dirname(os.path.abspath(__file__))  # states.json and source_map.csv live beside this file


def arg(name, default=None):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default


REPO = arg("--repo")  # the data repo to read
OUT = arg("--out")  # where the per-bill files go
RAW = arg("--raw")  # the raw scrape repos (only for a state with an earlier_scrape setting)
ORIGINALS_ON = arg("--originals-on", "main")
DOCS = arg("--documents")  # the fetch's <repo>.jsonl
if ORIGINALS_ON not in ("main", "files"):
    sys.exit("--originals-on must be main or files")
if arg("--rehash-sample") is not None and int(arg("--rehash-sample")) < 1:
    sys.exit("--rehash-sample must be 1 or more (leave it out to re-hash every original)")


def made_by():
    """'govbot substance builder <commit>': the govbot commit this program was run from, so a line can
    be traced to the code that wrote it; '+local changes' when this folder has uncommitted edits."""
    git = ["git", "-C", HERE]
    commit = subprocess.run(git + ["rev-parse", "--short=12", "HEAD"], capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(git + ["status", "--porcelain", "--", "."], capture_output=True, text=True).stdout.strip()
    return f"govbot substance builder {commit or 'unknown commit'}" + (" +local changes" if dirty else "")


FILES_ROOT = arg("--files-root")
if FILES_ROOT is not None and not os.path.isdir(FILES_ROOT):
    sys.exit(f"--files-root {FILES_ROOT} doesn't exist: without the originals every held text would read as "
             "'link only'")
BILLS = arg("--bills")
CARRY = "--carry-over" in sys.argv
MADE_BY = arg("--made-by") or made_by()
if not MADE_BY.startswith("govbot substance builder "):
    sys.exit("--made-by must start with 'govbot substance builder '")
SOURCES = ["state_title", "state_tags", "state_statutes", "state_summary", "sponsor_statement",
           "fiscal_note", "committee_report", "state_text", "pdf_text", "amendment_text", "amendment_summary"]
TEXT_SOURCES = {"state_text", "pdf_text", "amendment_text"}

CAVEATS = {
    "from_pdf": "Read from a PDF by govbot's extract step (pdfplumber, or PyPDF2 or PyMuPDF if that found no text). Page headers, line numbers and hyphenation can be mixed into the words, tables can be scrambled, and formatting (bold, struck-through) is lost. Check the original before quoting it.",
    "from_word": "Read from a Word file (.docx) by govbot's extract step (python-docx): the body's paragraphs and tables in document order, text boxes included. Headers, footers, footnotes, endnotes, comments and images are left out, and so are footnote reference marks, symbol-font characters and embedded chunks; hidden text is read like any other. A table is one line per row, its cells split by ' | '. Check the original before quoting it.",
    "markup_marked_inline": "The original marks some words by formatting or as tracked changes, and this text keeps them, in brackets that are govbot's, not the state's: [struck: ...] struck-through, [underlined: ...] underlined, [deleted: ...] and [inserted: ...] tracked changes. In a marked-up reprint struck-through words are ones the bill deletes and underlined words ones it adds; elsewhere underline can be plain emphasis.",
    "deleted_words_unmarked": "The original marks words the bill deletes (struck through) and adds (underlined). This plain text keeps the deleted words with no marking, so deleted and new words look the same. Read the original to tell them apart.",
    "words_run_together": "Many words run together because the spaces were lost when the text was read from the PDF (e.g. 'Thisbillprohibits'). Searching for a phrase may miss it.",
    "little_text": "Very little text was found (under 200 characters). The original may be a scan, a cover page or a placeholder.",
    "garbled_characters": "Some characters are garbled (e.g. 'â€™' for an apostrophe) by an old govbot download bug, fixed 2026-11-29 (PR #339). The original will be downloaded again.",
    "cut_by_rule": "Cut out of the bill text by a fixed pattern (see 'state_note'). If the state changes its layout the cut can come out wrong or empty.",
    "from_earlier_scrape": "Copied from an earlier OpenStates scrape, because the current scraper no longer collects it. It is the state's text as of that date.",
    "kept_as_printed": "Kept exactly as printed. Illinois prints some entries with no space between them (e.g. '5-103065 ILCS' is '5-1030' followed by '65 ILCS'), so one entry can hold two cites. The state's bill XML lists them separately (not collected yet).",
    "state_mislabels": "OpenStates stores this under a field whose name suggests something else; see 'state_note'.",
    "page_text_mixed_in": "Text from the state's web page around the bill (its heading, menus) is mixed into the bill's words.",
    "line_numbers_in_text": "The printed line numbers are mixed into the words, sometimes with no space between ('15plants'). Searching for a phrase may miss it.",
    "replaced_characters": "Some characters could not be read and are the replacement mark '\ufffd' (see 'count'): bytes that weren't valid text, replaced by govbot's extract step or when this file was read.",
    # Why govbot has no text for a version (status tried_failed). The first five are the reasons govbot's
    # extract step records in metadata.json (_processing.text_extraction_unavailable).
    "download_failed": "Govbot's extract step could not download the document.",
    "no_text_layer": "The PDF has no text layer (most likely a scan), and govbot doesn't read text from images.",
    "parsing_failed": "The document was downloaded but its text could not be read.",
    "placeholder_only": "The state's page had no text, only a placeholder (one filled in by JavaScript, or a notice such as 'too large for display'); the state_note says which.",
    "no_versions_found": "Govbot's extract step found no version it could download.",
    # A version posted only in a type govbot doesn't read yet (status link_only: nothing was tried). Extract
    # records the same codes as the bill's reason; this program says them on the version's own line.
    "word_not_read": "The state posts this version only as an old-format Word file (.doc), and govbot doesn't read those yet (it reads .docx). The link is to the Word file.",
    "format_not_read": "The state posts this version only in a format govbot doesn't read yet: its link isn't labelled XML, HTML or PDF and isn't a Word .docx file (see 'link').",
    # A Word file behind a .docx link that govbot's extract step downloaded and couldn't read (status tried_failed).
    "word_old_format": "The link names a Word .docx file, but the file the state's server sent is an old-format Word file (.doc), which govbot doesn't read yet.",
    "word_encrypted": "The Word file is password-protected (encrypted), so govbot can't read its text.",
    "original_held_no_text": "Govbot holds the original (see 'original') but no text read from it: reading it failed or was never finished.",
    # Documents fetched for the archive repos after their sessions (decision 8, the 2026-12-08 fetch).
    "fetched_later": "Fetched by govbot from the state's link after the session (see 'original.fetched_at'). The state may have changed or replaced the document since the bill was acted on.",
    "link_gone": "The state's server says the document is no longer at this link (see 'state_note').",
    "link_refused": "The state's server refused govbot's request (see 'state_note'); the document may still be there for a browser.",
    "http_error": "The state's server answered with an error (see 'state_note').",
    "too_big": "The document is over 20 MB, so govbot didn't keep it.",
    "large_pdf": "The PDF is over govbot's limit for a full read (300 pages or 20 MB; 'count' is its pages, when known): its text was read page by page with one tool, and it was not checked for struck-through (deleted) words.",
}

# What this program did not check, per kind of line (decision 2: a line only looks clean if we checked it).
# Never empty for extracted text, so an empty 'caveats' can't be read as "nothing could be wrong".
NOT_CHECKED = {
    "scanned_pages": "Pages that are images (scanned) give no text and are left out without a mark; only a PDF with no text at all is detected.",
    "tables_and_layout": "Tables, columns and indentation were not checked; they can come out scrambled or flattened.",
    "deleted_words_check_unrecorded": "Govbot's extract step has flagged PDFs with struck-through (deleted) words since 2026-07-20, but doesn't record that it looked: no flag can mean none were found or that the check didn't run.",
    "other_deletion_markup": "Deleted words are looked for only as <strike>, <s>, <del>, changed=\"deleted\" and line-through, in the first 5 MB; marked any other way, they are not detected.",
    "other_word_markup": "Marked words are looked for only as strike-through (single or double), underline and tracked changes, set on the words or by their style; marked any other way (colour, highlight), they are not marked.",
    "extractor_not_recorded": "Govbot's extract step didn't record which tool read this text, or its version ('not recorded' in 'extractor'): this text was saved before it did, so the extraction can't be re-run with the same tool to check it.",
    "cut_not_compared": "The cut block was not compared with any separate copy the state publishes.",
    "pattern_may_miss": "Found by a fixed pattern; entries written any other way are not listed.",
    "not_compared_with_state": "Taken from OpenStates' scrape as it is; not compared with the state's own site.",
    "content_not_read": "Govbot holds only the link: nothing in the document was read or checked, and the link may have stopped working.",
    "bill_not_checked": "Comes from what the state publishes in general (govbot's source map), not from looking at this bill.",
    "reason_per_bill": "Govbot's extract step records one reason per bill, not per version; this version may have failed for another reason.",
    "section_not_cut": "This section isn't cut out of the document, so whether this document really has one wasn't checked.",
    "not_fetched_site_skipped": "Not fetched: govbot stopped asking this site after its first answers for this session were all failures (see 'state_note').",
}
NOT_CHECKED_TEXT = {  # extracted text, by the format it was read from
    "pdf": ["scanned_pages", "tables_and_layout", "extractor_not_recorded"],
    "html": ["tables_and_layout", "other_deletion_markup", "extractor_not_recorded"],
    "xml": ["tables_and_layout", "other_deletion_markup", "extractor_not_recorded"],
    "word": ["tables_and_layout", "other_word_markup", "extractor_not_recorded"],
}
# Which program read the text. Govbot's extract step (actions/extract) names the tool and its version in
# the text's header ("Extracted With:", "Extractor Version:") for texts it saves once it records them; texts
# saved before then don't, and for them tool_used and version say NOT_RECORDED, with extractor_not_recorded
# in not_checked.
EXTRACTORS = {
    "pdf": "pdfplumber, else PyPDF2, else PyMuPDF (the first that returns text)",
    "html": "BeautifulSoup (html.parser)",
    "xml": "Python xml.etree.ElementTree",
    "word": "python-docx",
}
NOT_RECORDED = "not recorded"


def safe_filename(url, note, ext):
    """Same as actions/extract/utils/text_extraction.py create_safe_filename."""
    fn = url.split("/")[-1]
    if not fn or "." not in fn:
        fn = f"bill_content.{ext}"
    v = re.sub(r"[^\w\s-]", "", note).strip()
    v = re.sub(r"[-\s]+", "_", v)
    if v:
        name, e = fn.rsplit(".", 1)
        fn = f"{name}_{v}.{e}"
    return cap_filename(fn)


NAME_MAX, TEXT_SUFFIX = 255, "_extracted.txt"


def cap_filename(fn):
    """Same as actions/extract/utils/text_extraction.py cap_filename: a name too long for the filesystem (it or
    its extracted text's name over NAME_MAX bytes) is cut, with 12 hex digits of its sha256; others are kept."""
    name, dot, ext = fn.rpartition(".")
    if not dot:
        name, ext = fn, ""
    if len((name + TEXT_SUFFIX).encode("utf-8")) <= NAME_MAX and len(fn.encode("utf-8")) <= NAME_MAX:
        return fn
    tag = "_" + hashlib.sha256(fn.encode("utf-8")).hexdigest()[:12]
    room = NAME_MAX - max(len(TEXT_SUFFIX), len(dot + ext)) - len(tag)
    return f"{name.encode('utf-8')[:room].decode('utf-8', 'ignore')}{tag}{dot}{ext}"


def text_name(fn, ext):
    if fn.endswith(f".{ext}"):
        return fn.replace(f".{ext}", "_extracted.txt")
    if fn.endswith(f".{ext.upper()}"):
        return fn.replace(f".{ext.upper()}", "_extracted.txt")
    return fn.rsplit(".", 1)[0] + "_extracted.txt"


def kind_of(media_type):
    m = (media_type or "").lower().split(";")[0].strip()
    if "html" in m:  # text/html, application/xhtml+xml
        return "html"
    if m in ("text/xml", "application/xml") or m.endswith("+xml"):  # not Word's ...openxmlformats... types
        return "xml"
    return "pdf" if "pdf" in m else None


# A version's kinds, best first, and the extension extract saves each under (Word: .docx)
VERSION_KINDS = ("xml", "html", "pdf", "word")
EXT = {"xml": "xml", "html": "html", "pdf": "pdf", "word": "docx"}


def version_kind(link):
    """kind_of for a version's link, plus 'word' for a .docx: its media type says wordprocessingml, or it names no
    kind read here and its path ends .docx. Same rule as actions/extract/utils/text_extraction.py is_docx_link.
    Old Word (.doc) isn't read (unread_format)."""
    m = (link.get("media_type") or "").lower()
    if "wordprocessingml" in m:
        return "word"
    k = kind_of(m)
    if k or any(t in m for t in ("xml", "html", "pdf")):
        return k
    return "word" if (link.get("url") or "").lower().split("?")[0].split("#")[0].endswith(".docx") else None


def extract_downloads(link):
    """A link govbot's extract step downloads (actions/extract/utils/text_extraction.py version_candidates, less
    text/plain): labelled text/xml, text/html or application/pdf, or a Word .docx."""
    m = (link.get("media_type") or "").lower()
    return any(t in m for t in ("text/xml", "text/html", "application/pdf")) or version_kind(link) == "word"


def unread_format(links):
    """'word_not_read' when a version's links are all of kinds this program doesn't read (not labelled xml, html or
    pdf, and not a .docx) and one is an old Word file (msword, or a link ending .doc); 'format_not_read' when none is
    Word; None
    when it has no link or one it reads. govbot's extract step has the same rule (actions/extract/utils/
    text_extraction.py unread_format): it downloads nothing for such a version."""
    links = [x for x in links or [] if x.get("url")]
    if not links or any(version_kind(x) for x in links):
        return None
    for x in links:
        m = (x.get("media_type") or "").lower()
        if "msword" in m or "wordprocessingml" in m or x["url"].lower().split("?")[0].split("#")[0].endswith((".doc", ".docx")):
            return "word_not_read"
    return "format_not_read"


def read_extracted(path):
    """Split our *_extracted.txt into (header dict, the bill's own words)."""
    raw = open(path, encoding="utf-8", errors="replace").read()
    head, sep, body = raw.partition("=" * 80)
    if not sep:
        return {}, raw
    h = {"visual_markup": "Visual Markup Detected: true" in head}
    m = re.search(r"^Large Document: (\d+|unknown) pages, (\d+) bytes", head, re.M)  # extract's light read
    if m:
        h["large_document"] = {"pages": int(m.group(1)) if m.group(1).isdigit() else None, "bytes": int(m.group(2))}
    for key, label in (("tool_used", "Extracted With"), ("version", "Extractor Version")):
        m = re.search(rf"^{label}: *(\S.*?) *$", head, re.M)
        if m:
            h[key] = m.group(1)
    return h, body.lstrip("\n")


def quality(text, read_from, header, original_bytes):
    c = []
    if read_from == "word":  # extract marks struck/underlined words inline and says so in the header
        c.append("from_word")
        if header.get("visual_markup"):
            c.append("markup_marked_inline")
    elif read_from == "pdf":
        c.append("from_pdf")
        if header.get("visual_markup"):
            c.append("deleted_words_unmarked")
        large = header.get("large_document")
        if large:
            c.append({"code": "large_pdf", "says": CAVEATS["large_pdf"],
                      **({"count": large["pages"]} if large["pages"] is not None else {})})
    elif original_bytes is not None:
        low = original_bytes[:5_000_000].lower()
        if any(m in low for m in (b"<strike", b"<s>", b"<del", b'changed="deleted"', b"line-through")):
            c.append("deleted_words_unmarked")
    words = re.findall(r"[A-Za-z]+", text)
    if words and sum(len(w) >= 25 for w in words) / len(words) > 0.01:
        c.append("words_run_together")
    if len(text.strip()) < 200:
        c.append("little_text")
    if "â€" in text or "Ã©" in text or "ï»¿" in text:
        c.append("garbled_characters")
    return c


def caveat_list(codes):
    """Caveat codes (or ready {code, says, count} dicts) as objects, each code once."""
    out, seen = [], set()
    for c in codes:
        d = c if isinstance(c, dict) else {"code": c, "says": CAVEATS[c]}
        if d["code"] not in seen:
            seen.add(d["code"]); out.append(d)
    return out


def extract_step(kind, header):
    """Which tool read a text extract saved: from its header if extract recorded it, else NOT_RECORDED."""
    return {"by": "govbot extract", "tools": EXTRACTORS[kind],
            "tool_used": header.get("tool_used") or NOT_RECORDED, "version": header.get("version") or NOT_RECORDED}


# Fetched documents: the fetch's record per (bill folder, url), the last try winning, and govbot extract's
# own HTML/XML functions (actions/extract/utils), so anyone can re-run the reading and get the same text.
FETCHED = {}
if DOCS:
    for raw in open(DOCS, encoding="utf-8"):
        rec = json.loads(raw)
        FETCHED[(rec["bill_dir"], rec["url"])] = rec
    BLOBS = os.path.join(os.path.dirname(os.path.abspath(DOCS)), "blobs")


def _extract_fn(module, fn):
    spec = importlib.util.spec_from_file_location(module, f"{HERE}/../extract/utils/{module}.py")
    m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
    return getattr(m, fn)


def served_kind(content_type, body, labelled):
    """html or xml: what the server sent (its content type, else the first bytes), the scraper's label for the
    link only when those say nothing. UT's scraper labels its fiscal notes text/xml; the server sends HTML.
    None when it is neither (e.g. a PDF answer): not read, rather than read as HTML."""
    k = kind_of(content_type)
    if k in ("html", "xml"):
        return k
    head = body[:1024].lstrip(b"\xef\xbb\xbf \t\r\n").lower()
    if head.startswith(b"<!doctype html") or b"<html" in head[:300]:
        return "html"
    if head.startswith(b"<?xml"):
        return "xml"
    if (content_type or "").strip() or head.startswith(b"%pdf"):  # the server said, or the bytes show, something else
        return None
    return kind_of(labelled) if kind_of(labelled) in ("html", "xml") else None


def read_document(kind, body):
    """(text, extractor) for a fetched document, read the way govbot extract reads a version."""
    if kind == "xml":
        got = _extract_fn("xml_extractor", "extract_text_from_xml")(body)
        tool = {"by": "govbot substance builder", "tools": "govbot extract's extract_text_from_xml (Python xml.etree.ElementTree)",
                "tool_used": "Python xml.etree.ElementTree", "version": f"Python {platform.python_version()}"}
    else:
        import bs4
        got = _extract_fn("html_extractor", "extract_text_from_html")(body)
        tool = {"by": "govbot substance builder", "tools": "govbot extract's extract_text_from_html (BeautifulSoup, html.parser)",
                "tool_used": "BeautifulSoup html.parser",  # html.parser is Python's own: its version matters too
                "version": f"beautifulsoup4 {bs4.__version__}, Python {platform.python_version()}"}
    return (None if "error" in got else got.get("raw_text", "")), tool, got.get("error")


def line(bill, source, row, by_settings=False, **kw):
    """Every key always present, so every state and bill reads the same way.
    by_settings: a rule in the state's settings made this line (its source, label, a cut, a caveat), so a run on
    a session the settings weren't checked on says so in its not_checked."""
    d = {"bill": bill, "id": None, "source": source, "status": None, "label": None, "version": None,
         "date": None, "written_by": (row or {}).get("written_by") or None,
         "published_as": [x.strip() for x in ((row or {}).get("read_from") or "").replace(",", ";").split(";")
                          if x.strip() and x.strip() != "n/a"],
         "read_from": None, "how": None, "extractor": None, "text": None, "items": None, "original": None,
         "link": None, "caveats": [], "not_checked": [], "state_note": None, "where_to_get_it": None, "made_by": MADE_BY}
    for k, v in kw.items():
        d[k] = v
    cav = list(d["caveats"])
    bad = sum(t.count("\ufffd") for t in [d["text"] or ""] + list(d["items"] or []))
    if bad:  # decision 2: replaced characters are a caveat, with their count
        cav.append({"code": "replaced_characters", "says": CAVEATS["replaced_characters"], "count": bad})
    d["caveats"] = caveat_list(cav)
    nc = [k if isinstance(k, dict) else {"code": k, "says": NOT_CHECKED[k]} for k in list(d["not_checked"]) + [
          c for c in RUN_NOT_CHECKED if by_settings or c["code"] != "settings_checked_on_other_session"]]
    d["not_checked"] = list({c["code"]: c for c in nc}.values())  # each code once
    return d


# What this run's settings leave unchecked, on every line (sessions.run_not_checked): set by main().
RUN_NOT_CHECKED = []
# The state's none_for_bill_types rules, {source: rule} (sessions.none_for_bill_types): set by main().
NONE_FOR_TYPES = {}


def status_line(bill, source, row, looked=False, by_settings=None):
    """No bill-level evidence for this source: say why, from the source map.
    looked: this program read a field of this bill for it (the settings' fields, or the defaults with none). That
    changes how the line says it was checked, not the status, which comes from the map alone. Where the map says
    we collect the source (yes, or partly with a coverage that doesn't start "every"), an empty field gives
    none_for_this_bill. Where it says we don't, or "partly" with a coverage starting "every" (the state has it
    for every bill, we hold it for some), the status is not_collected, with where to get it. So a "partly" row
    whose coverage is "most ..." (RI's summaries) still says none_for_this_bill for a bill with an empty field.
    by_settings (default: looked): a setting decided this line (see line())."""
    ex = (row.get("exists") or "").lower()
    coll = (row.get("collected_now") or "").lower()
    if ex == "no":
        st = "not_published"
    elif ex != "yes":
        st = "unsure"
    elif (row.get("read_from") or "").strip().lower() in ("", "n/a"):
        st = "not_online"
    elif coll == "stopped":
        st = "stopped"
    elif coll == "pdf_link_only" and source != "pdf_text":
        st = "not_collected"
    elif coll == "partly" and (row.get("coverage") or "").lower().startswith("every"):
        st = "not_collected"  # the state has it for every bill; we collect it for some
    elif coll in ("yes", "partly", "pdf_link_only"):
        st = "none_for_this_bill"
    else:
        st = "not_collected"
    note = row.get("state_quirk") or None
    coverage = (row.get("coverage") or "").strip()
    # "unsure" (or n/a) says nothing about which bills have it, so it isn't given as "Published for"
    if st in ("none_for_this_bill", "not_collected") and coverage.lower() not in ("", "unsure", "n/a"):
        note = f"Published for: {coverage}." + (f" {note}" if note else "")
    return line(bill, source, row, by_settings=looked if by_settings is None else by_settings, id=f"{source}:status", status=st, state_note=note,
                not_checked=["not_compared_with_state"] if looked else ["bill_not_checked"],
                where_to_get_it=(row.get("best_source") or None) if st in ("not_collected", "stopped", "unsure") else None)


def ruled_says(says):
    """state_settings_unchecked's words on a line a none_for_bill_types rule decided: what the state publishes
    comes from the source map and that rule, not the map alone (Substance's review of #709)."""
    only = "comes only from govbot's source map."
    both = ("comes from govbot's source map and from the state's rules by bill type in states.json "
            "(none_for_bill_types), which decided this line.")
    return says.replace(only, both) if only in says else f"{says.rstrip('.')}. {both[0].upper()}{both[1:]}"


def first_match(rules, note):
    for r in rules:
        if re.search(r["match"], note or ""):
            return r
    return None


def load_earlier(cfg, sess):
    """{identifier without spaces: [abstract dicts]} from one raw scrape commit, for the session it names."""
    e = cfg.get("earlier_scrape")
    if not e or e.get("session") != sess:
        return {}
    if RAW is None:
        if CARRY:  # its lines are kept from each bill's current substance.jsonl
            return {}
        sys.exit(f"{e['raw_repo']}: this session's settings read an earlier scrape: give --raw, or --carry-over")
    repo = f"{RAW}/{e['raw_repo']}"
    st = e["raw_repo"].split("-")[0]
    names = subprocess.run(["git", "-C", repo, "ls-tree", "--name-only", e["commit"], f"_data/{st}/"],
                           capture_output=True, text=True, check=True).stdout.split()
    names = [n for n in names if os.path.basename(n).startswith("bill_")]
    p = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    out = {}
    for n in names:
        p.stdin.write(f"{e['commit']}:{n}\n".encode()); p.stdin.flush()
        hdr = p.stdout.readline().split()
        data = p.stdout.read(int(hdr[2])); p.stdout.read(1)
        d = json.loads(data)
        vals = d.get(e["field"]) or []
        if vals:
            out[d["identifier"].replace(" ", "")] = vals
    p.stdin.close(); p.wait()
    return out


def current_unavailable(proc):
    """(extract's 'unavailable' record if it is current, else None; the record if it is stale, else None).
    Extract writes text_extraction_unavailable when a run gets no text and text_extraction_latest_update when
    a run gets some, and never clears the first: a record older than the last good run is out of date."""
    rec = proc.get("text_extraction_unavailable")
    if not rec:
        return None, None
    def when(t):
        try:
            return datetime.datetime.fromisoformat((t or "").rstrip("Z"))
        except ValueError:
            return None
    good, checked = when(proc.get("text_extraction_latest_update")), when(rec.get("checked_at"))
    if good and (not checked or good > checked):
        return None, rec
    return rec, None


UNREAD_FORMATS = ("word_not_read", "format_not_read")
WORD_FILE_REASONS = ("word_old_format", "word_encrypted")  # about a file sent for a .docx link


def extract_reasons(rec, docx=False):
    """extract's recorded reason codes ('download_failed+no_text_layer') as caveats, for a version this program
    can read: the unread-format codes are about the bill's other versions (each has its own link_only line), so
    they're left out, and so are the Word-file codes unless this version has a .docx link (docx); [] when nothing
    else is left."""
    reasons = [x for x in (rec.get("reason") or "").split("+") if x] or ["no_versions_found"]
    return [c if c in CAVEATS else {"code": c, "says": f"Govbot's extract step gave the reason '{c}'."}
            for c in reasons if c not in UNREAD_FORMATS and (docx or c not in WORD_FILE_REASONS)]


def carried_lines(bill_dir):
    """--carry-over: ({link: [lines]} of the fetch's lines, [earlier scrape lines]) from the bill's current
    substance.jsonl, each only when this run lacks its input (--documents, --raw)."""
    if not CARRY or not os.path.exists(f"{bill_dir}/substance.jsonl"):
        return {}, []
    current = [json.loads(x) for x in open(f"{bill_dir}/substance.jsonl", encoding="utf-8") if x.strip()]
    docs = collections.defaultdict(list)
    if not DOCS:
        for l in current:
            if sessions.fetched_url(l):
                docs[sessions.fetched_url(l)].append(l)
    return docs, ([l for l in current if l["how"] == "earlier_scrape"] if RAW is None else [])


def missing_originals(bill_key, bill_dir, files):
    """--files-root: stop when the bill's folder isn't there, or an original its current substance.jsonl names
    in refs/govbot/files isn't, or the extracted text beside it when the line holds that text (a fetch that failed
    or got nothing): its lines would turn into 'link only' or 'tried_failed' while refs/govbot/files holds them."""
    if not os.path.isdir(files):
        sys.exit(f"{bill_key}: no {files} under --files-root: this bill's originals weren't put there")
    if not os.path.exists(f"{bill_dir}/substance.jsonl"):
        return
    gone = []
    for x in open(f"{bill_dir}/substance.jsonl", encoding="utf-8"):
        l = json.loads(x) if x.strip() else {}
        o = l.get("original") or {}
        if o.get("branch") != "files" or not o.get("path"):
            continue
        need = [o["path"]]
        if l.get("status") == "have" and l.get("how") == "extracted" and l.get("version") is not None:
            # a version's text extract saved beside its original (a fetched document's text is in its line)
            d, fn = os.path.split(o["path"])
            need.append(f"{d}/{text_name(fn, EXT.get(l.get('read_from'), l.get('read_from') or ''))}")
        gone += [p for p in need if not os.path.exists(f"{FILES_ROOT}/{p}")]
    if gone:
        sys.exit(f"{bill_key}: {len(gone)} file(s) its substance.jsonl names on files aren't under --files-root "
                 f"(e.g. {gone[0]})")


def build_bill(st, cfg, rows, bill_dir, rel_dir, bill_key, earlier, stats):
    md = json.load(open(f"{bill_dir}/metadata.json"))
    files = f"{FILES_ROOT}/{rel_dir}/files" if FILES_ROOT else f"{bill_dir}/files"
    if FILES_ROOT:
        missing_originals(bill_key, bill_dir, files)
    carried_docs, carried_earlier = carried_lines(bill_dir)
    have_src = collections.defaultdict(list)
    searched = collections.defaultdict(list)  # source -> what a fixed pattern searched and didn't find (decision 2)
    fields = sessions.fields(cfg)
    unavailable, stale = current_unavailable(md.get("_processing") or {})

    def add(l):
        # The same id twice (e.g. one document listed twice in a bill): one line, saying it was listed again.
        dup = next((x for x in have_src[l["source"]] if x["id"] == l["id"]), None)
        if dup:
            again = f"listed again{' as ' + repr(l['label']) if l['label'] and l['label'] != dup['label'] else ''}"
            url, dup_url = (l["link"] or (l["original"] or {}).get("source_url")), (dup["link"] or (dup["original"] or {}).get("source_url"))
            if url and url != dup_url:
                again += f", at {url}"
            dup["state_note"] = f"{dup['state_note']}; {again}" if dup["state_note"] else again
            stats["duplicate_ids_merged"][l["source"]] += 1
            return
        have_src[l["source"]].append(l)

    # 1. Small items copied from metadata.json fields, labelled per state.
    seen_titles = set()
    for fname in ("title", "other_titles", "subject", "abstracts", "citations"):
        spec = fields.get(fname)
        val = md.get(fname)
        if not spec or not val:
            continue
        if fname == "title":
            s = spec["source"]
            seen_titles.add(val.strip())
            add(line(bill_key, s, rows[s], id=f"{s}:title", status="have", label=spec["label"], by_settings=True, read_from="data",
                     how="copied", text=val, state_note=spec.get("note"), not_checked=["not_compared_with_state"]))
        elif fname == "other_titles":
            for i, t in enumerate(val):
                s = spec["source"]
                if t.get("title", "").strip() in seen_titles:
                    continue
                seen_titles.add(t["title"].strip())
                add(line(bill_key, s, rows[s], id=f"{s}:other_titles:{i}", status="have", label=spec["label"],
                         by_settings=True, read_from="data", how="copied", text=t["title"], not_checked=["not_compared_with_state"]))
        elif fname == "subject":
            s = spec["source"]
            add(line(bill_key, s, rows[s], id=f"{s}:subject", status="have", label=spec["label"], by_settings=True, read_from="data",
                     how="copied", items=list(val), not_checked=["not_compared_with_state"]))
        elif fname == "citations":
            # one line: the bill's cites, each once (NY repeats them once per print), in the order given; `types`
            # keeps only those citation_types (e.g. ["proposed"]: the laws a bill would change, not a chapter law)
            s = spec["source"]
            kept = [c for c in val if isinstance(c, dict) and (c.get("citation") or "").strip()
                    and ("types" not in spec or c.get("citation_type") in spec["types"])]
            cites = list(dict.fromkeys(c["citation"].strip() for c in kept))
            if cites:
                pubs = sorted({c["publication"] for c in kept if c.get("publication")})  # of the cites kept only
                add(line(bill_key, s, rows[s], id=f"{s}:citations", status="have", label=spec["label"], by_settings=True,
                         read_from="data", how="copied", items=cites, not_checked=["not_compared_with_state"],
                         state_note="; ".join(x for x in (spec.get("note"), ("published in " + ", ".join(pubs)) if pubs else None) if x) or None))
        elif fname == "abstracts":
            for i, a in enumerate(val):
                sp = spec.get("by_note", {}).get(a.get("note", ""), spec) if "by_note" in spec else spec
                if "source" not in sp:  # a note states.json doesn't name: counted, and flagged by check.py
                    stats["abstracts_unmapped"][a.get("note", "")] += 1
                    continue
                s = sp["source"]
                if sp.get("skip_if_same_as") and a.get("abstract", "").strip() in seen_titles:
                    continue
                cav = ["state_mislabels"] if s != "state_summary" else []
                # label_from_note: the note is the label ("summary"). label_with_note: the label, then the note in
                # parentheses, for a note that alone would read as something else (usa's is the version's stage,
                # "Introduced in Senate": "CRS summary (Introduced in Senate)").
                note = a.get("note") or ""
                if sp.get("label_with_note"):
                    label = f"{sp['label']} ({note})" if note else sp["label"]
                elif sp.get("label_from_note"):
                    label = note or sp["label"]
                else:
                    label = sp["label"]
                add(line(bill_key, s, rows[s], id=f"{s}:abstracts:{i}", status="have", label=label,
                         by_settings=True, read_from="data", how="copied", text=a.get("abstract"), caveats=cav, not_checked=["not_compared_with_state"],
                         state_note=("OpenStates field 'abstracts' (note '%s')" % a.get("note", "")) if cav else sp.get("note")))

    # 2. Versions: the text we extracted, pointing at the original.
    texts_for_cut = []
    unread_pdfs = []  # (version, date, PDF link, why) for versions whose text wasn't read from HTML/XML
    unread_versions = 0  # versions (state_text) whose text wasn't read, with or without a PDF link
    for vi, v in enumerate(md.get("versions") or []):
        note = v.get("note", "")
        rule = first_match(cfg.get("version_sources", []), note)
        if rule and rule.get("skip"):
            continue
        found = None
        for pref in VERSION_KINDS:
            for lk in v.get("links") or []:
                if version_kind(lk) == pref:
                    fn = safe_filename(lk["url"], note, EXT[pref])
                    for sub in ("", "documents/"):
                        if os.path.exists(f"{files}/{sub}{fn}") and os.path.exists(f"{files}/{sub}{text_name(fn, EXT[pref])}"):
                            found = (lk, pref, sub + fn, sub + text_name(fn, EXT[pref]))
                            break
                    if found:
                        break
            if found:
                break
        if not found:
            lk = (v.get("links") or [{}])[0]
            held = None  # an original saved without its text: extraction was tried and failed (decision 2)
            for pref in VERSION_KINDS:
                for lk2 in v.get("links") or []:
                    if version_kind(lk2) == pref and not held:
                        fn = safe_filename(lk2["url"], note, EXT[pref])
                        for sub in ("", "documents/"):
                            if not held and os.path.exists(f"{files}/{sub}{fn}"):
                                held = (lk2, pref, sub + fn)
            unread = None if held else unread_format(v.get("links"))  # posted only as Word (or another kind not read)
            if (not held and not unread and unavailable and "format_not_read" in (unavailable.get("reason") or "").split("+")
                    and not any(extract_downloads(x) for x in v.get("links") or [])):
                # a kind this program reads but extract doesn't download (application/xml alone): extract named
                # it format_not_read, and the line says so rather than nothing
                unread = "format_not_read"
            # the source follows the file held (a held PDF is pdf_text), else the first link; a version posted only
            # in a format not read (PR's Word files) is the state's text, not a PDF's. Word is always state_text: right
            # wherever the source map lists state_text as Word (PR, NC, SC, WV, CT); a jurisdiction whose map says it
            # has no state_text would get published_as [] here. None has a Word-only version today (11 repos checked,
            # 2027-01-02): look at the map before one does.
            s = rule["source"] if rule else (("pdf_text" if held[1] == "pdf" else "state_text") if held
                                             else "state_text" if unread
                                             else ("state_text" if version_kind(lk) in ("xml", "html", "word") else "pdf_text"))
            pdf = next((x for x in v.get("links") or [] if kind_of(x.get("media_type")) == "pdf"), None)
            unread_versions += s == "state_text"
            if s == "state_text" and pdf:  # no text read for this version: its PDF is not 'not needed'
                unread_pdfs.append((note, v.get("date"), pdf, "no text of this version was read (see the state_text line)"))
            word = next((x for x in v.get("links") or [] if version_kind(x) == "word"), None)
            why = extract_reasons(unavailable, docx=bool(word)) if unavailable else []
            if word and not any(version_kind(x) in ("xml", "html", "pdf") for x in v.get("links") or []):
                # a Word-only (.docx) version extract reads but holds no text of. no_versions_found was set before
                # extract read Word, word_not_read can't be told from a mark set before it (or an old .doc file
                # behind a .docx link): neither says this file failed, so only the other reasons are kept
                why = [c for c in why if (c if isinstance(c, str) else c["code"]) != "no_versions_found"]
                lk = word
            else:
                word = None
            if held:
                lk2, kind, fn = held
                ob = open(f"{files}/{fn}", "rb").read()
                sha = hashlib.sha256(ob).hexdigest()
                add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="tried_failed", label=note, version=note,
                         by_settings=bool(rule), date=v.get("date") or None, read_from=kind, link=lk2.get("url"),
                         caveats=["original_held_no_text"] + why,
                         not_checked=["reason_per_bill"] if unavailable else [],
                         state_note=f"govbot's extract step marked this bill's text unavailable (checked {unavailable.get('checked_at')})" if unavailable else None,
                         original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha, "bytes": len(ob),
                                   "media_type": lk2.get("media_type"), "source_url": lk2.get("url"), "other_formats": []},
                         where_to_get_it="the original (see 'original'), or the link"))
            elif unread:
                # nothing was tried: govbot holds the state's link, and the caveat says why it holds only that
                # the Word file, when there is one (else the first link: an application/xml one extract named)
                lk = next((x for x in v["links"] if unread_format([x]) == unread), v["links"][0])
                add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", label=note, version=note,
                         by_settings=bool(rule), date=v.get("date") or None, link=lk.get("url"), caveats=[unread],
                         not_checked=["content_not_read"],
                         where_to_get_it="the link (a Word file)" if unread == "word_not_read" else "the link"))
            elif why:
                add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="tried_failed", label=note, version=note,
                         by_settings=bool(rule), date=v.get("date") or None, link=lk.get("url"), caveats=why,
                         not_checked=["reason_per_bill"],
                         state_note=f"govbot's extract step marked this bill's text unavailable (checked {unavailable.get('checked_at')})",
                         where_to_get_it="the link"))
            elif word and unavailable:
                add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", label=note, version=note,
                         by_settings=bool(rule), date=v.get("date") or None, link=lk.get("url"),
                         not_checked=["content_not_read", "reason_per_bill"],
                         state_note=(f"not read yet: govbot's extract step marked this bill's text unavailable (reason "
                                     f"'{unavailable.get('reason')}', checked {unavailable.get('checked_at')}), which doesn't say "
                                     "this Word file failed; extract tries it at the bill's next check (15 days after that "
                                     "one, or sooner if the bill changes)"),
                         where_to_get_it="the link (a Word file)"))
            else:
                add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", label=note, version=note,
                         by_settings=bool(rule), date=v.get("date") or None, link=lk.get("url"), not_checked=["content_not_read"],
                         state_note=(f"an older 'unavailable' record (reason '{stale.get('reason')}', checked {stale.get('checked_at')}) "
                                     "predates govbot's last successful extract run for this bill, so it isn't used") if stale else None,
                         where_to_get_it="the link; govbot's extract step hasn't saved this version"))
            continue
        lk, kind, fn, tn = found
        s = rule["source"] if rule else ("pdf_text" if kind == "pdf" else "state_text")  # Word too: see the note above
        ob = open(f"{files}/{fn}", "rb").read()
        sha = hashlib.sha256(ob).hexdigest()
        header, text = read_extracted(f"{files}/{tn}")
        ph = cfg.get("placeholder_text", {}).get(kind)
        if ph and re.search(ph["pattern"], text):  # the state's page showed a notice, not the text (decision 2)
            pdf = next((x for x in v.get("links") or [] if kind_of(x.get("media_type")) == "pdf"), None)
            stats["placeholders"][s] += 1
            add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="tried_failed", label=note, version=note,
                     by_settings=True, date=v.get("date") or None, read_from=kind, link=(pdf or lk).get("url"), caveats=["placeholder_only"],
                     original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha, "bytes": len(ob),
                               "media_type": lk.get("media_type"), "source_url": lk.get("url"),
                               "other_formats": [{"media_type": x.get("media_type"), "url": x.get("url")} for x in v.get("links") or [] if x is not lk]},
                     state_note=ph["note"],
                     where_to_get_it="the PDF version (the link)" if pdf else "the state's site; the saved page is only a notice"))
            unread_versions += s == "state_text"
            if pdf and s == "state_text":  # its PDF is the only copy of the text: not 'not needed'
                unread_pdfs.append((note, v.get("date"), pdf, "the only copy of this version's text: the state's HTML page for it shows a placeholder (see the state_text line)"))
            continue
        cav = quality(text, kind, header, ob if kind != "pdf" else None)
        if s == "amendment_text":  # amendments are often one line ("Page 2-line 4 Delete entirely.")
            cav = [c for c in cav if c != "little_text"]
        cav += cfg.get("text_caveats", {}).get(kind, [])  # decision 2: known problems as codes, not only a note
        ext = extract_step(kind, header)
        nc = list(NOT_CHECKED_TEXT[kind])
        if NOT_RECORDED not in (ext["tool_used"], ext["version"]):  # extract named the tool and its version
            nc.remove("extractor_not_recorded")
        if kind == "pdf" and not header.get("visual_markup"):
            nc.insert(1, "deleted_words_check_unrecorded")
        others = [{"media_type": x.get("media_type"), "url": x.get("url")} for x in v.get("links") or [] if x is not lk]
        tn_note = cfg.get("text_notes", {}).get(kind)
        add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="have", label=note, version=note,
                 by_settings=bool(rule) or bool(cfg.get("text_caveats", {}).get(kind)) or bool(tn_note),
                 date=v.get("date") or None, read_from=kind, how="extracted", extractor=ext, text=text,
                 original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha, "bytes": len(ob),
                           "media_type": lk.get("media_type"), "source_url": lk.get("url"), "other_formats": others},
                 caveats=cav, not_checked=nc, state_note=tn_note))
        texts_for_cut.append((note, kind, text, cav, sha, nc, ext))
        for rule2 in cfg.get("items_from_original", []):
            if kind != rule2["kind"]:
                continue
            got = sorted(set(m.decode("utf-8", "replace") for m in re.findall(rule2["regex"].encode(), ob)))
            if not got:
                searched[rule2["source"]].append(f"the '{note}' original ({kind}) for {rule2['regex']!r}: nothing found")
            if got:
                s2 = rule2["source"]
                add(line(bill_key, s2, rows[s2], id=f"{s2}:original:{sha}", status="have", label=rule2["label"], version=note,
                         read_from=kind, how="extracted", items=got, state_note=rule2.get("note"), not_checked=["pattern_may_miss"], by_settings=True,
                         extractor={"by": "govbot substance builder", "tools": "a fixed pattern on the original's bytes (states.json items_from_original)",
                                    "tool_used": "Python re", "version": platform.python_version()},
                         original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha, "bytes": len(ob)}))

    def add_fetched(d, s, common, links, fetched):
        """A line for a document the archive fetch tried (decision 8)."""
        stats["documents_fetched"][fetched["outcome"]] += 1
        lk = next(x for x in links if x.get("url") == fetched["url"])
        others = [{"media_type": x.get("media_type"), "url": x.get("url")} for x in links if x is not lk]
        why = f"fetched {fetched['at']}: " + (f"HTTP {fetched['http']}" if fetched.get("http") else (fetched.get("ftp") or fetched.get("why") or fetched.get("error") or fetched["outcome"]))
        if fetched["outcome"] == "ok":
            body = open(f"{BLOBS}/{fetched['sha256']}", "rb").read()
            sha = hashlib.sha256(body).hexdigest()
            assert sha == fetched["sha256"], f"fetched body changed: {fetched['sha256']}"
            kind = served_kind(fetched.get("content_type"), body, lk.get("media_type"))
            if kind is None:  # neither HTML nor XML: this program doesn't read it (no file added)
                add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="tried_failed", link=lk.get("url"),
                         caveats=["fetched_later", {"code": "parsing_failed", "says": CAVEATS["parsing_failed"] +
                                  f" (the server sent {fetched.get('content_type') or 'something that is neither HTML nor XML'}; this program reads only HTML and XML)"}],
                         where_to_get_it="the link", **{**common, "state_note": "; ".join(x for x in (common["state_note"], why) if x)}))
                return None
            labelled = kind_of(lk.get("media_type"))
            if labelled and labelled != kind:  # the state's label and what its server sent disagree: say so
                stats["documents_label_differs"][f"{labelled}->{kind}"] += 1
                common = {**common, "state_note": "; ".join(x for x in (common["state_note"],
                          f"the state's link says {lk.get('media_type')}, its server sent {fetched.get('content_type') or kind}; read as {kind}") if x)}
            text, tool, err = read_document(kind, body)
            if lk["url"] in url_paths or sha in sha_paths:  # the same document again in this bill (same link or same bytes): one file
                path = url_paths.get(lk["url"]) or sha_paths[sha]
                url_paths[lk["url"]] = path
            else:
                name = safe_filename(lk["url"], d.get("note", ""), kind)
                stem, ext = name.rsplit(".", 1)
                if ext.lower() in ("xml", "html", "htm") and (ext.lower() == "xml") != (kind == "xml"):
                    name = f"{stem}.{kind}"  # the file's extension says what it is
                if name.lower() in used_names:  # two documents with the same name in one bill: keep both
                    stem, ext = name.rsplit(".", 1)
                    name = next(f"{stem}_{i}.{ext}" for i in range(2, 99) if f"{stem}_{i}.{ext}".lower() not in used_names)
                    stats["documents_renamed"][s] += 1
                used_names.add(name.lower())
                path = url_paths[lk["url"]] = sha_paths[sha] = f"{rel_dir}/files/documents/{name}"
                stats["documents_to_add"].append({"path": path, "blob": sha, "bytes": len(body)})
            original = {"branch": ORIGINALS_ON, "path": path, "sha256": sha, "bytes": len(body),
                        "media_type": fetched.get("content_type") or lk.get("media_type"), "source_url": lk.get("url"),
                        "other_formats": others, "fetched_at": fetched["at"]}
            if text is None or not text.strip():
                add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="tried_failed", read_from=kind, link=lk.get("url"),
                         original=original, caveats=["fetched_later", {"code": "parsing_failed", "says": CAVEATS["parsing_failed"] + (f" ({err})" if err else " (no text in it)")}],
                         where_to_get_it="the original (see 'original'), or the link", **common))
                return None
            add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="have", read_from=kind, how="extracted",
                     extractor=tool, text=text, original=original,
                     caveats=quality(text, kind, {}, body) + ["fetched_later"],
                     not_checked=[c for c in NOT_CHECKED_TEXT[kind] if c != "extractor_not_recorded"], **common))
            return original
        if fetched["outcome"] == "skipped_site":
            add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", link=lk.get("url"),
                     not_checked=["not_fetched_site_skipped", "content_not_read"],
                     **{**common, "state_note": "; ".join(x for x in (common["state_note"], f"not fetched: {fetched.get('why') or 'site skipped'}") if x)},
                     where_to_get_it="the link"))
            return
        code = {"js_placeholder": "placeholder_only", "too_big": "too_big", "error": "download_failed"}.get(fetched["outcome"])
        if not code:  # http_<code>
            http = fetched["outcome"].split("_", 1)[1]
            code = "link_gone" if http in ("404", "410") else "link_refused" if http in ("401", "403") else "http_error"
        add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="tried_failed", link=lk.get("url"), caveats=[code],
                 **{**common, "state_note": "; ".join(x for x in (common["state_note"], why) if x)}, where_to_get_it="the link"))
        return

    # 3. Documents. Extract doesn't download them; for the archive repos the HTML/XML ones were fetched
    # (decision 8) and, given --documents, become lines with their text. The rest are the state's link.
    carried_used = {}  # url -> the carried lines given to its first listing (a document listed twice)
    used_names = set()  # files/documents/ names in this bill, lower-cased (a clone on macOS ignores case)
    url_paths = {}  # a fetched document's url -> its path, so a document listed twice is one file
    sha_paths = {}  # ... and its sha256 -> its path, so two links to the same bytes are one file too
    for di, d in enumerate(md.get("documents") or []):
        rule = first_match(cfg.get("document_sources", []), d.get("note", ""))
        if not rule or rule.get("skip"):
            stats["documents_unmapped"][d.get("note", "")[:40]] += 1
            continue
        s = rule["source"]
        common = dict(by_settings=True, label=d.get("note"), date=d.get("date") or None, state_note=rule.get("label_note"),
                      written_by=rule.get("written_by") or rows[s].get("written_by") or None)
        links = d.get("links") or [{}]
        fetched = next((FETCHED[(rel_dir, x.get("url"))] for x in links if (rel_dir, x.get("url")) in FETCHED), None)
        held = None  # the document's original, when govbot holds it with its text
        again = next((x.get("url") for x in links if x.get("url") in carried_used), None)
        carried = None if again else next((x.get("url") for x in links if x.get("url") in carried_docs), None)
        if fetched:
            held = add_fetched(d, s, common, links, fetched)
        elif again:  # listed again: its carried lines are already in (the run that made them merged the listings
            # into one line saying "listed again"; kept byte for byte, so a listing new since then is only counted)
            stats["carried_over"]["listed_again"] += 1
            held = next((l["original"] for l in carried_used[again] if l["status"] == "have"), None)
        elif carried:  # --carry-over: the fetch's lines for this document, as they are
            carried_used[carried] = carried_docs.pop(carried)
            for l in carried_used[carried]:
                add(l)
            stats["carried_over"]["documents"] += len(carried_used[carried])
            held = next((l["original"] for l in carried_used[carried] if l["status"] == "have"), None)
        else:
            lk = links[0]
            kind = kind_of(lk.get("media_type"))
            add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", link=lk.get("url"),
                     not_checked=["content_not_read"],
                     where_to_get_it=f"the link ({kind or lk.get('media_type') or 'unknown format'}); govbot doesn't download documents yet",
                     **common))
        lk = links[0]
        for inside in cfg.get("also_inside", []):  # a section inside the document, not cut out yet
            if re.search(inside["document_match"], d.get("note", "")):
                s2 = inside["source"]
                if held:  # govbot holds the document: the section's words are in its line
                    add(line(bill_key, s2, rows[s2], id=f"{s2}:url:{lk.get('url')}", status="not_needed", label=inside["label"], by_settings=True,
                             link=lk.get("url"), original=held, not_checked=["section_not_cut"],
                             state_note=f"inside the document '{d.get('note')}', which govbot holds: its text is in the {s} line with this original; the section isn't cut out yet"))
                else:
                    add(line(bill_key, s2, rows[s2], id=f"{s2}:url:{lk.get('url')}", status="link_only", label=inside["label"], by_settings=True,
                             link=lk.get("url"), state_note=f"inside the document '{d.get('note')}'", not_checked=["content_not_read"],
                             where_to_get_it="that section of the linked document; not cut out yet"))

    for ls in carried_docs.values():  # documents gone from metadata.json, or listed at another URL now
        stats["carried_over_dropped"].extend(f"{bill_key} {l['id']}" for l in ls)

    # 4. Blocks cut out of the bill text by a fixed pattern. searched[source]: what each rule actually
    # searched (only texts of the versions it names) and what came of it, for a rule_found_nothing line.
    for rule in cfg.get("cut_from_text", []):
        for note, kind, text, cav, sha, nc, ext in texts_for_cut:
            if not re.search(rule["versions"], note):
                continue
            # Three plain searches (start marker, end marker, optional split), never one big lazy
            # pattern: that was quadratic on a text lacking the end marker (IL HB5663 hung the first run).
            a = re.search(rule["start"], text)
            e = re.compile(rule["end"], re.M).search(text, a.end()) if a else None
            if not a or not e:
                stats["cut_absent"][rule["source"]] += 1
                why = (f"the '{note}' text for {rule['start']!r} … {rule['end']!r}: "
                       + ("start not found" if not a else "start found, end not found"))
                searched[rule["source"]].append(why)
                if rule.get("items_source"):  # its cite is read from the same block
                    searched[rule["items_source"]].append(why)
                continue
            block, cite = text[a.end():e.start()], ""
            if rule.get("split"):
                parts = re.split(rule["split"], block.strip(), maxsplit=1)
                if len(parts) == 2 and (not rule.get("cite") or re.match(rule["cite"], parts[0].strip())):
                    cite, block = parts  # otherwise no cite: the whole block is the summary
            if not block.strip():
                stats["cut_absent"][rule["source"]] += 1
                why = f"the '{note}' text for {rule['start']!r} … {rule['end']!r}: nothing between them"
                searched[rule["source"]].append(why)
                if rule.get("items_source"):
                    searched[rule["items_source"]].append(why)
                continue
            body = block.strip()
            s = rule["source"]
            norm = re.sub(r"\s+", "", body)
            dup = next((l for l in have_src[s] if l["how"] == "cut_from_text" and re.sub(r"\s+", "", l["text"] or "") == norm), None)
            if dup:  # same block printed again in a later version: one line, naming every version
                dup["state_note"] += f"; the same text is printed in the '{note}' version"
                continue
            keep = [c for c in cav if (c["code"] if isinstance(c, dict) else c)
                    in ("from_pdf", "words_run_together", "garbled_characters", "large_pdf")]
            add(line(bill_key, s, rows[s], id=f"{s}:cut:{sha}", status="have", label=rule["label"], version=note, by_settings=True,
                     read_from=kind, how="cut_from_text", extractor=ext, text=body, caveats=keep + ["cut_by_rule"],
                     not_checked=nc + ["cut_not_compared"],
                     state_note=f"cut from the '{note}' text: from {rule['start']!r} to {rule['end']!r}" + (f", the statute cite before {rule['split']!r} kept apart" if rule.get("split") else "")))
            stats["cut_ok"][s] += 1
            cite = cite.strip()
            if rule.get("items_source") and not cite:
                searched[rule["items_source"]].append(f"the '{note}' text before the {rule['label']!r}: no statute cite printed there")
            if rule.get("items_source") and cite:
                s2 = rule["items_source"]
                if re.search(rule.get("items_skip", "^$"), cite):
                    searched[s2].append(f"the '{note}' text before the {rule['label']!r}: only {cite!r} (the list is in the bill's index, not cut)")
                else:
                    add(line(bill_key, s2, rows[s2], id=f"{s2}:cut:{sha}", status="have", label="statutes cited with the synopsis", by_settings=True,
                             version=note, read_from=kind, how="cut_from_text", extractor=ext,
                             not_checked=nc + ["cut_not_compared"], items=[x.strip() for x in re.split(r"\s{2,}", cite) if x.strip()],
                             caveats=["cut_by_rule"] + ([rule["items_caveat"]] if rule.get("items_caveat") else []), state_note="the statute cite printed before the synopsis; a long list is only in the bill's index ('See Index'), not cut"))

    # 5. A field the scraper no longer collects, from an earlier scrape (only when nothing else has it).
    e = cfg.get("earlier_scrape")
    if carried_earlier and (not e or any(l["status"] == "have" for l in have_src[e["source"]])):
        # superseded: the bill's own data (a field, a cut, a fetched document) has it now, or no setting reads it
        stats["carried_over_superseded"].extend(f"{bill_key} {l['id']}" for l in carried_earlier)
    elif e and carried_earlier:  # --carry-over without --raw: this bill's earlier scrape lines, as they are
        for l in carried_earlier:
            add(l)
        stats["carried_over"]["earlier_scrape"] += len(carried_earlier)
    elif e:
        old = earlier.get(md.get("identifier", "").replace(" ", "")) or earlier.get(os.path.basename(bill_dir))
        s = e["source"]
        if old:
            cut = [l for l in have_src[s] if l["how"] == "cut_from_text"]
            if not cut and any(l["status"] == "have" for l in have_src[s]):
                stats["earlier_not_needed"][s] += 1  # the bill's own data has it (e.g. copied from the field)
            elif cut:
                a = re.sub(r"\s+", " ", old[0].get("abstract", "")).strip()
                b = re.sub(r"\s+", " ", cut[0]["text"]).strip()
                stats["earlier_vs_cut"]["same" if a == b else "differ"] += 1
                if a != b and len(stats["earlier_vs_cut_examples"]) < 5:
                    stats["earlier_vs_cut_examples"].append({"bill": bill_key, "earlier": a[:300], "cut": b[:300]})
            else:
                for i, a in enumerate(old):
                    add(line(bill_key, s, rows[s], id=f"{s}:earlier:{i}", status="have", label=e["label"], by_settings=True,
                             read_from="data", how="earlier_scrape", text=a.get("abstract"), caveats=["from_earlier_scrape"],
                             not_checked=["not_compared_with_state"],
                             state_note=f"OpenStates scrape of {e['date']} (raw commit {e['commit']}). {e['why']}"))

    for note, date, pdf, why in unread_pdfs:
        add(line(bill_key, "pdf_text", rows["pdf_text"], id=f"pdf_text:url:{pdf.get('url')}", status="link_only", label=note,
                 version=note, date=date or None, link=pdf.get("url"), not_checked=["content_not_read"],
                 state_note=why, where_to_get_it="the link"))

    unsearched = collections.defaultdict(list)  # source -> why a pattern for it had nothing to search
    for r in cfg.get("cut_from_text", []):
        why = f"no saved text of a version the pattern reads ({r['versions']!r})"
        unsearched[r["source"]].append(why)
        if r.get("items_source"):  # its cite is read from the same block: not searched either
            unsearched[r["items_source"]].append(why)
    for r in cfg.get("items_from_original", []):
        unsearched[r["source"]].append(f"no saved {r['kind']} original for the pattern to read")
    looked = {sp.get("source") for sp in fields.values() if isinstance(sp, dict)}
    looked |= {sp.get("source") for spec in fields.values() if isinstance(spec, dict) for sp in spec.get("by_note", {}).values()}

    # 6. One line per source: the evidence lines, or a status line saying why there are none.
    out = []
    kinds = md.get("classification") or []
    kinds = {kinds} if isinstance(kinds, str) else {k for k in kinds if isinstance(k, str)}  # a lone string is one type
    ruled = set()  # sources a none_for_bill_types rule decided: unsorted_fields leaves them as the rule says
    for s in SOURCES:
        rule = NONE_FOR_TYPES.get(s)
        if have_src[s]:
            out.extend(have_src[s])
        elif rule and kinds & set(rule["classification"]):
            # The state publishes none for this type of bill (states.json none_for_bill_types): not "not collected",
            # which would send a reader to look for it. Said with the map's coverage, like any status line. It comes
            # before the text sources' own branches below, so sessions refuses a rule for state_text or pdf_text.
            l = status_line(bill_key, s, rows[s], looked=s in looked)
            l["status"], l["where_to_get_it"] = "none_for_this_bill", None
            note = rule["note"].strip()
            if not note.endswith((".", "!", "?")):
                note += "."
            l["state_note"] = f"{note} {l['state_note']}" if l["state_note"] else note
            # With no settings, state_settings_unchecked says what the state publishes comes only from the source
            # map: on this line the rule said it too (Substance's review of #709).
            l["not_checked"] = [{**c, "says": ruled_says(c["says"])} if c["code"] == "state_settings_unchecked" else c
                                for c in l["not_checked"]]
            out.append(l)
            ruled.add(s)
        elif s == "pdf_text" and not unread_versions and any(l["status"] == "have" for l in have_src["state_text"]):
            out.append(line(bill_key, s, rows[s], id=f"{s}:status", status="not_needed",
                            state_note="Each version's text was read from a machine-readable copy (see the state_text lines); the PDF links are in their original.other_formats."))
        elif s == "state_text" and have_src["pdf_text"] and (rows[s].get("exists") or "").lower() != "yes":
            out.append(status_line(bill_key, s, rows[s]))
        elif searched[s]:  # decision 2: our pattern found nothing, which is not "the state has none"
            out.append(line(bill_key, s, rows[s], id=f"{s}:status", status="rule_found_nothing", by_settings=True,
                            not_checked=["pattern_may_miss"],
                            state_note="searched " + "; ".join(searched[s]),
                            where_to_get_it=(rows[s].get("best_source") or None)))
        elif unsearched[s]:  # a pattern for it, but nothing saved for it to read: nothing was searched
            l = status_line(bill_key, s, rows[s], looked=s in looked, by_settings=True)  # the pattern is a setting
            gap = "not searched: " + "; ".join(dict.fromkeys(unsearched[s]))
            note = (l["state_note"] or "").rstrip()
            if note and not note.endswith((".", "!", "?")):
                note += "."
            l["state_note"] = f"{note} {gap[0].upper()}{gap[1:]}." if note else f"{gap[0].upper()}{gap[1:]}."
            out.append(l)
        else:
            out.append(status_line(bill_key, s, rows[s], looked=s in looked))
    if not cfg:
        unsorted_fields(md, out, ruled)
    return out


def unsorted_fields(md, out, ruled=()):
    """No settings: a status line saying the bill has none of a source, or that govbot doesn't collect it, is
    false when a field the builder doesn't read without settings is filled and could hold it. Unsure instead.
    Except a source in ruled: a none_for_bill_types rule says the state publishes none for this type of bill, so
    a filled field can't be it (an IA resolution's fiscal note is no EXPLANATION)."""
    why = collections.defaultdict(list)
    for fname, srcs in sessions.UNSORTED_FIELDS.items():
        val = md.get(fname) or []
        if not val:
            continue
        eg = [str(x.get("note") or x.get("citation") or "") for x in val[:3] if isinstance(x, dict)]
        eg = ", ".join(repr(x) for x in eg if x)
        for src in srcs:
            why[src].append(f"the bill's '{fname}' field has {len(val)} entr{'y' if len(val) == 1 else 'ies'}"
                            + (f" ({eg})" if eg else ""))
    for l in out:
        if (l["id"] == f"{l['source']}:status" and l["source"] in why and l["source"] not in ruled
                and l["status"] in ("none_for_this_bill", "not_collected")):
            l["status"] = "unsure"
            l["state_note"] = ("; ".join(why[l["source"]]) + ". With no settings for this state they weren't sorted "
                               "into sources, so this may be among them.")
            l["where_to_get_it"] = "the bill's metadata.json"


def main():
    st = sys.argv[1]
    limit = int(sys.argv[sys.argv.index("--limit") + 1]) if "--limit" in sys.argv else None
    try:
        sess = sessions.pick(REPO, st, arg("--session"))
    except ValueError as e:
        sys.exit(f"{st}: {e}")
    cfg = sessions.settings(st)
    RUN_NOT_CHECKED[:] = sessions.run_not_checked(cfg, sess)
    try:
        NONE_FOR_TYPES.update({r["source"]: r for r in sessions.none_for_bill_types(st)})
    except ValueError as e:
        sys.exit(str(e))  # it names states.json and the state
    unknown = sorted(set(NONE_FOR_TYPES) - set(SOURCES))
    if unknown:
        sys.exit(f"{st}: states.json none_for_bill_types names a source that isn't one: {', '.join(unknown)}")
    rows = {r["source"]: r for r in csv.DictReader(open(f"{HERE}/source_map.csv", encoding="utf-8")) if r["state"] == st}
    for s in SOURCES:  # a source the map has no row for: its status lines say "unsure"
        rows.setdefault(s, {"state": st, "source": s})
    rel_base = sessions.bills_base(st, sess)
    bills_dir = f"{REPO}/{rel_base}"
    earlier = load_earlier(cfg, sess)
    stats = {"state": st, "session": sess, "settings": "checked on this session" if not RUN_NOT_CHECKED
             else RUN_NOT_CHECKED[0]["code"], "limit": limit, "bills": 0, "lines": 0, "bytes": 0, "text_bytes": 0,
             "status": collections.defaultdict(collections.Counter), "how": collections.Counter(),
             "caveats": collections.Counter(), "cut_ok": collections.Counter(), "cut_absent": collections.Counter(),
             "documents_unmapped": collections.Counter(), "earlier_vs_cut": collections.Counter(),
             "earlier_vs_cut_examples": [], "earlier_bills": len(earlier), "max_bill_bytes": [0, None],
             "documents_fetched": collections.Counter(), "documents_renamed": collections.Counter(), "documents_to_add": [],
             "documents_label_differs": collections.Counter(), "duplicate_ids_merged": collections.Counter(),
             "placeholders": collections.Counter(),
             "abstracts_unmapped": collections.Counter(), "earlier_not_needed": collections.Counter(),
             "carried_over": collections.Counter(), "carried_over_superseded": [], "carried_over_dropped": [],
             "files_root": bool(FILES_ROOT), "only_bills": BILLS is not None}
    names = sorted(os.listdir(bills_dir))
    if BILLS is not None:  # only these bills (extract's run: the bills it just handled)
        wanted = {x.strip() for x in open(BILLS, encoding="utf-8") if x.strip()}
        if not wanted:
            sys.exit(f"{st}: --bills {BILLS} names no bills: nothing to build")
        missing = sorted(wanted - set(names))
        if missing:
            near = {n.lower(): n for n in names}
            hint = [f"{m} (did you mean {near[m.lower()]}? names match exactly)" for m in missing[:5] if m.lower() in near]
            sys.exit(f"{st}: --bills names bills the session doesn't have: {', '.join(hint or missing[:5])}")
        names = [n for n in names if n in wanted]
    if limit:  # spread the sample across the session, not the first N folders
        names = names[::max(1, len(names) // limit)][:limit]
    built = set()
    for b in names:
        bd = f"{bills_dir}/{b}"
        if not os.path.exists(f"{bd}/metadata.json"):
            continue
        built.add(b)
        key = f"{st}~{sess}~{b}"
        lines = build_bill(st, cfg, rows, bd, f"{rel_base}/{b}", key, earlier, stats)
        od = f"{OUT}/{st}/{sess}/{b}"
        os.makedirs(od, exist_ok=True)
        blob = "".join(json.dumps(l, ensure_ascii=False) + "\n" for l in lines).encode()
        open(f"{od}/substance.jsonl", "wb").write(blob)
        stats["bills"] += 1; stats["lines"] += len(lines); stats["bytes"] += len(blob)
        if len(blob) > stats["max_bill_bytes"][0]:
            stats["max_bill_bytes"] = [len(blob), key]
        for l in lines:
            stats["status"][l["source"]][l["status"]] += 1
            if l["how"]:
                stats["how"][f"{l['source']}:{l['how']}"] += 1
            for c in l["caveats"]:
                stats["caveats"][f"{l['source']}:{c['code']}"] += 1
            if l["text"]:
                stats["text_bytes"] += len(l["text"].encode())
    stats["made_by"] = MADE_BY
    stats["made_at"] = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    # The commit the repo was read at, and whether its session folder had uncommitted changes: step 7 commits
    # only onto that commit, and only from a clean folder (the run reads the files, not the commit).
    git = ["git", "-C", REPO]
    stats["repo_commit"] = subprocess.run(git + ["rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip() or None
    stats["repo_changes"] = len(subprocess.run(git + ["status", "--porcelain", "--", rel_base], capture_output=True,
                                               text=True).stdout.splitlines())
    if DOCS:  # the fetched documents the lines point to: added to the repo with them (step 7)
        json.dump({"blobs": BLOBS, "files": stats["documents_to_add"]}, open(f"{OUT}/{st}.documents.json", "w"), indent=1)
    elif os.path.exists(f"{OUT}/{st}.documents.json"):  # an earlier run's list: not this run's output
        os.remove(f"{OUT}/{st}.documents.json")
    stats["documents_to_add"] = len(stats["documents_to_add"])
    # An earlier run's checks are not this run's: if the checks below crash, none is left for commit.py to trust.
    if os.path.exists(f"{OUT}/{st}.checks.json"):
        os.remove(f"{OUT}/{st}.checks.json")
    json.dump(stats, open(f"{OUT}/{st}.stats.json", "w"), indent=1, default=dict)
    print(st, stats["bills"], "bills", stats["lines"], "lines", round(stats["bytes"] / 1e6, 1), "MB")
    # Step 5: check everything this run wrote, and save the result beside it.
    sys.path.insert(0, HERE)
    import check
    sample = arg("--rehash-sample")
    result = check.run(st, REPO, OUT, built=built, rehash_sample=int(sample) if sample else None, files_root=FILES_ROOT)
    json.dump(result, open(f"{OUT}/{st}.checks.json", "w"), indent=1)
    print(check.summary(result))
    if not result["ok"]:
        sys.exit(f"{st}: checks failed; see {OUT}/{st}.checks.json")


if __name__ == "__main__":
    main()
