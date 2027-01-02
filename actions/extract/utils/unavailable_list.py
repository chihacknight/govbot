#!/usr/bin/env python3
"""The repo's .extraction_unavailable.json: every bill still marked unavailable.

The per-bill mark in metadata.json (`_processing.text_extraction_unavailable`, set by
mark_bill_unavailable) is the source. A mark is current until a later run gets text for the bill:
extract then stamps `_processing.text_extraction_latest_update` and, in two-branch mode only, also
drops the mark; in the old layout the mark stays, older than that stamp. So a mark whose
checked_at is earlier than text_extraction_latest_update is stale and isn't listed (the same rule
as actions/substance/build.py current_unavailable).

This file is a summary of the current marks, rebuilt from all of them at every save, whichever
run set them: one entry per bill (bill_id, reason, checked_at, metadata_file relative to the
repo), sorted by path. With no current marks the file is removed. It is written only when its
bytes change, so a run with no change leaves it as it was.

Run by every save (scripts/save.sh: the 30-minute checkpoints and the action's last step), after
the save has put back any stamps it must, so the list matches what is committed on every outcome,
a failed or timed-out extraction included:

    python3 utils/unavailable_list.py <repo>

Before 2027-01-01 the file held only the bills the last run found (a run that found none left
the old list), and its paths were the runner's absolute ones.
"""

from __future__ import annotations

import datetime
import json
import os
import sys
from pathlib import Path
from typing import Any

FILE = ".extraction_unavailable.json"
MARK = "text_extraction_unavailable"
GOOD = "text_extraction_latest_update"


def _when(t):
    """A stamp as a datetime, or None. A string is parsed as in actions/substance/build.py current_unavailable; a
    stamp that isn't a string (only hand-edited data) is None here, so it can't stop the rebuild."""
    if not isinstance(t, str):
        return None
    try:
        d = datetime.datetime.fromisoformat(t[:-1] + "+00:00" if t.endswith("Z") else t)
    except ValueError:
        return None
    return d if d.tzinfo is None else (d - d.utcoffset()).replace(tzinfo=None)  # naive UTC, as build.py stamp_time


def is_stale(proc: dict, mark: dict) -> bool:
    """True when a run got text for the bill after the mark was set."""
    good, checked = _when(proc.get(GOOD)), _when(mark.get("checked_at"))
    if not good:
        return False
    try:
        return not checked or good > checked
    except TypeError:  # one stamp has a timezone and the other not: keep the mark listed
        return False


def marked_bills(repo: Path) -> list[dict[str, Any]]:
    """Every bill in the repo whose metadata.json carries a current mark, sorted by path. Reads
    each metadata.json once and parses only the ones that name the mark (about 6 s for usa-119's
    21,054 bills on an external SSD). A file that can't be read or parsed is skipped with a
    warning; the others are still listed."""
    out = []
    for path in repo.glob("country:us/state:*/sessions/*/bills/*/metadata.json"):
        rel = path.relative_to(repo).as_posix()
        try:
            raw = path.read_bytes()
            if MARK.encode() not in raw:
                continue
            data = json.loads(raw)
        except (OSError, ValueError) as e:
            print(f"::warning::{FILE}: skipped {rel} ({e})")
            continue
        proc = data.get("_processing") if isinstance(data, dict) else None
        mark = proc.get(MARK) if isinstance(proc, dict) else None
        if not mark:
            continue
        if not isinstance(mark, dict):
            print(f"::warning::{FILE}: skipped {rel} (its {MARK} isn't an object)")
            continue
        if is_stale(proc, mark):
            continue
        out.append({
            "bill_id": path.parent.name,
            "reason": mark.get("reason"),
            "checked_at": mark.get("checked_at"),
            "metadata_file": rel,
        })
    return sorted(out, key=lambda e: e["metadata_file"])


def write(repo: Path) -> tuple[int, bool]:
    """Rebuild the file from the marks. Returns (how many bills it lists, whether the file was
    there before)."""
    entries = marked_bills(repo)
    target = repo / FILE
    existed = target.exists()
    if not entries:
        target.unlink(missing_ok=True)
        return 0, existed
    text = json.dumps(entries, indent=2, ensure_ascii=False) + "\n"
    if not existed or target.read_bytes() != text.encode("utf-8"):
        # Written beside it and moved in: a run killed or a disk full midway leaves the old list, never half a new
        # one, and a write that fails takes its .tmp away (the old layout's `git add -A` would commit it)
        tmp = target.with_name(target.name + ".tmp")
        try:
            tmp.write_text(text, encoding="utf-8")
            os.replace(tmp, target)
        except BaseException:
            tmp.unlink(missing_ok=True)
            raise
    return len(entries), existed


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print("usage: unavailable_list.py <repo>", file=sys.stderr)
        return 2
    listed, existed = write(Path(argv[0]))
    note = "" if listed else (" (file removed)" if existed else " (no file)")
    print(f"📝 {FILE}: {listed} bills still marked unavailable{note}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
