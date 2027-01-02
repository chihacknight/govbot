"""Originals too big for refs/govbot/files, and the repo's list of them for a separate store.

GitHub refuses a push with any file of 100 MiB (104,857,600 bytes) or more, and warns over 50 MiB. One such file
in refs/govbot/files would make every save's push of it fail, and main waits for it (scripts/save.sh exits 3), so
the repo would stop updating until someone stepped in. So an original is kept in refs/govbot/files only up to
LIMIT, 95 MiB, a margin under GitHub's refusal. Everything at or under it is kept as before, byte for byte
(MA's and PR's originals of 50 to 83 MiB already there stay, and nothing is deleted).

Above LIMIT, extract (text_extraction.py) doesn't write the original, and:
- a PDF's text is still read and kept (the download is in memory already, and pdf_extractor gives any PDF over
  its 20 MB full-read limit the light read, page by page with PyMuPDF); its _extracted.txt says the original
  wasn't kept (HEADER). An HTML or XML page over LIMIT isn't parsed (a parser's tree of a 95 MiB page can take
  gigabytes), and the version's reason is too_big;
- the file is added to LIST, .windycivi/originals_too_big.jsonl on main: one line per (bill, url, sha256) with the
  version, media type, size and when it was seen. It is only ever added to (a line already there isn't written
  again), and it is committed with the rest of .windycivi/ at every save. It is the to-do list of a separate
  store for these files (release assets take up to 2 GiB each, or Drive); that store isn't built yet, and it
  needs Tamara's OK. Until then the state's link is the only copy govbot points to.
- the substance builder reads LIST and gives the version's line a too_big caveat with the limit and its size.

FilesView.record (files_branch.py), where every file enters refs/govbot/files, refuses a new or changed file
over LIMIT whatever wrote it: it isn't recorded, the log has an ::error:: naming it, and it goes on LIST
(found_by "files guard"). So no push can carry a file GitHub refuses, and main is never held up by one.
"""
import datetime
import hashlib
import json
import os
from pathlib import Path
from typing import Optional

# 95 MiB. EXTRACT_MAX_ORIGINAL_BYTES is for tests only: a small limit, so no test needs a 95 MiB download.
LIMIT = int(os.environ.get("EXTRACT_MAX_ORIGINAL_BYTES") or 95 * 1024 * 1024)
LIST = ".windycivi/originals_too_big.jsonl"
HEADER = "Original Not Kept"  # the _extracted.txt header line of a text whose original is over LIMIT


def mib(n: int) -> str:
    return f"{n / 1024 / 1024:.1f} MiB"


def header_line(size: int, sha256: str) -> str:
    return (f"{HEADER}: {size} bytes, sha256 {sha256} -- over govbot's {mib(LIMIT)} limit for refs/govbot/files; "
            f"listed in {LIST} for a separate store. This text was read from it when it was downloaded.\n")


def workspace_of(bill_dir: Path) -> Optional[Path]:
    """The data repo a bill folder is in (the folder holding country:us), or None."""
    parts = Path(bill_dir).resolve().parts
    return Path(*parts[:parts.index("country:us")]) if "country:us" in parts else None


def bill_of(bill_dir: Path) -> Optional[str]:
    """The bill's folder relative to its repo (country:us/state:<st>/sessions/<s>/bills/<bill>), or None."""
    ws = workspace_of(bill_dir)
    return Path(bill_dir).resolve().relative_to(ws).as_posix() if ws else None


def entries(workspace: Path) -> list:
    path = Path(workspace) / LIST
    if not path.exists():
        return []
    return [json.loads(x) for x in path.read_text(encoding="utf-8").splitlines() if x.strip()]


def listed(bill_dir: Path, url: str) -> Optional[dict]:
    """The newest LIST entry for this bill's url, or None."""
    ws, bill = workspace_of(bill_dir), bill_of(bill_dir)
    if not ws:
        return None
    found = [e for e in entries(ws) if e.get("bill") == bill and e.get("url") == url]
    return found[-1] if found else None


def add(bill_dir: Path, *, url: Optional[str], version: Optional[str], media_type: Optional[str], size: int,
        sha256: str, text_kept: bool, found_by: str = "extract", path: Optional[str] = None) -> dict:
    """Append the file to LIST, unless its (bill, url, sha256, path) is there already. Returns the entry."""
    ws, bill = workspace_of(bill_dir), bill_of(bill_dir)
    if not ws:
        raise ValueError(f"{bill_dir} isn't in a data repo (no country:us folder above it)")
    entry = {"bill": bill, "version": version, "url": url, "path": path, "media_type": media_type, "bytes": size,
             "sha256": sha256, "limit_bytes": LIMIT, "text_kept": text_kept, "found_by": found_by,
             "seen_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")}
    key = lambda e: (e.get("bill"), e.get("url"), e.get("sha256"), e.get("path"))
    for e in entries(ws):
        if key(e) == key(entry):
            return e
    out = Path(ws) / LIST
    out.parent.mkdir(parents=True, exist_ok=True)
    with open(out, "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")
    return entry


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()
