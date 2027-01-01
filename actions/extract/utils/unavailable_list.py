"""The repo's .extraction_unavailable.json: every bill still marked unavailable.

The per-bill mark in metadata.json (`_processing.text_extraction_unavailable`, set by
mark_bill_unavailable and cleared when text arrives) is the source. This file is a summary of
those marks, rebuilt from all of them every run, whichever run set them: one entry per bill
(bill_id, reason, checked_at, metadata_file relative to the repo), sorted by path. With no
marks the file is removed. It is written only when its bytes change, so a run with no change
leaves it as it was.

Before 2027-01-01 the file held only the bills the last run found (a run that found none left
the old list), and its paths were the runner's absolute ones.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

FILE = ".extraction_unavailable.json"
MARK = "text_extraction_unavailable"


def marked_bills(repo: Path) -> list[dict[str, Any]]:
    """Every bill in the repo whose metadata.json carries the mark, sorted by path. Reads each
    metadata.json once and parses only the ones that name the mark (about 6 s for usa-119's
    21,054 bills on an external SSD)."""
    out = []
    for path in repo.glob("country:us/state:*/sessions/*/bills/*/metadata.json"):
        raw = path.read_bytes()
        if MARK.encode() not in raw:
            continue
        try:
            mark = (json.loads(raw).get("_processing") or {}).get(MARK)
        except ValueError:
            continue
        if not mark:
            continue
        out.append({
            "bill_id": path.parent.name,
            "reason": mark.get("reason"),
            "checked_at": mark.get("checked_at"),
            "metadata_file": path.relative_to(repo).as_posix(),
        })
    return sorted(out, key=lambda e: e["metadata_file"])


def write(repo: Path) -> int:
    """Rebuild the file from the marks. Returns how many bills it lists."""
    entries = marked_bills(repo)
    target = repo / FILE
    if not entries:
        target.unlink(missing_ok=True)
        return 0
    text = json.dumps(entries, indent=2, ensure_ascii=False) + "\n"
    if not target.exists() or target.read_text(encoding="utf-8") != text:
        target.write_text(text, encoding="utf-8")
    return len(entries)
