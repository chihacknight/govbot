"""Votes a bill won't take: a vote dated before its session's start and before the
bill's first action (or the bill has no actions) isn't the bill's.

Votes often come before their bill: a placeholder folder holds them until the bill
arrives (postprocessors/cleanup_placeholders.py). But a vote can also belong to
another bill with the same number: IA's votes scraper read the 2026 journals and
filed 746 votes under 2027-2028, in 360 folders, night after night. Such votes are
set aside, not logged as the bill's. They go, one line each, to SET_ASIDE_FILE in
.windycivi/errors/, with the bill, the route, why, and the log line itself (byte for
byte, as a string). Three routes lead there:

- "filed": a vote not yet in a real bill's log, as tonight's scrape is filed
  (handlers/vote_event.py, file_votes). A vote already set aside for the bill (same
  dedupe_key and substance) isn't written again; a corrected version is, once.
- "took_placeholder": a real bill arrived in a placeholder folder; its lines from
  earlier nights are checked (tonight's lines were checked as they were filed).
- "folded": a placeholder folder folded into the bill spelled differently.

Surveyed 2027-01-02 on every data repo: the rule sets aside 0 of the 98,742 votes on
real bills and 0 of usa-119's 157 folded votes, and all 746 of IA's. Votes that
come first pass: they're dated after the bill's first action or inside the session.
Known limit: a wrong vote dated inside the session passes.

The check uses what the bill has when the vote is filed: a vote set aside that comes
back after its bill gains an earlier action, so that it now passes, is filed as new.
A session with no start date sets nothing aside; the run log says so once.
"""

import json
import re
from pathlib import Path
from typing import Any, Dict, Iterable, List, Optional, Set, Tuple, Union

from utils.log_jsonl import _append, dumps, read_lines, vote_substance

SET_ASIDE_FILE = "placeholder_votes_set_aside.jsonl"
ROUTES = ("took_placeholder", "folded", "filed")

# Sessions this run has already said have no start date (new_run clears it).
_said: Set[str] = set()


def new_run() -> None:
    """A run starts (process_and_save): say each session with no start date once more."""
    _said.clear()


def _day(value: Any) -> Optional[str]:
    """The YYYY-MM-DD a date or time starts with, or None."""
    text = str(value or "")
    return text[:10] if re.match(r"\d{4}-\d{2}-\d{2}", text) else None


def starts_of(jurisdiction: Optional[dict]) -> Dict[str, str]:
    """Session identifier -> start date (YYYY-MM-DD), from a jurisdiction file's
    contents. Sessions with no start date are left out."""
    starts = {}
    for session in (jurisdiction or {}).get("legislative_sessions") or []:
        start = _day(session.get("start_date"))
        if session.get("identifier") and start:
            starts[session["identifier"]] = start
    return starts


def session_starts(input_folder: Union[str, Path]) -> Dict[str, str]:
    """starts_of the scrape's jurisdiction file (the one .windycivi/sessions.json is
    made from, utils/file_utils.py); {} when there is none."""
    files = sorted(Path(input_folder).glob("jurisdiction_*.json"))
    if not files:
        return {}
    with open(files[0], "r", encoding="utf-8") as f:
        return starts_of(json.load(f))


def session_start(starts: Dict[str, str], session: str) -> Optional[str]:
    """The session's start, or None; the first time a run finds none, it says so."""
    if session not in starts:
        if session not in _said:
            _said.add(session)
            print(
                f"   ℹ️  Session {session} has no start date in the scrape's jurisdiction file: "
                "votes dated before their bill aren't checked"
            )
    return starts.get(session)


def first_action(metadata_file: Path) -> Optional[str]:
    """The bill's earliest action date (metadata.json), or None when it has none."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        actions = json.load(f).get("actions") or []
    dates = sorted(d for d in (_day(a.get("date")) for a in actions) if d)
    return dates[0] if dates else None


def why_not(vote: dict, start: Optional[str], first: Optional[str]) -> Optional[dict]:
    """Why the vote isn't the bill's (a dict for SET_ASIDE_FILE), or None. `start`
    is the session's start, `first` the bill's first action (None: no actions)."""
    voted = _day(vote.get("start_date"))
    if not start or voted is None or voted >= start:
        return None
    if first is None:
        return {"reason": "before_session_no_actions", "vote_date": voted,
                "session_start": start, "first_action": None}
    if voted < first:
        return {"reason": "before_session_and_first_action", "vote_date": voted,
                "session_start": start, "first_action": first}
    return None


def earlier_lines_to_set_aside(
    lines: List[dict], metadata_file: Path, start: Optional[str], first_seen: Optional[str]
) -> Dict[int, dict]:
    """Which lines from earlier nights (first_seen isn't this run's) aren't the
    bill's: index -> why. Tonight's lines are never set aside here: they are the
    bill's own scrape, checked as they were filed. Nothing without a run stamp."""
    if not start or first_seen is None:
        return {}
    first = first_action(metadata_file)
    aside = {}
    for at, line in enumerate(lines):
        if line.get("first_seen") != first_seen:
            why = why_not(line.get("vote_event") or {}, start, first)
            if why:
                aside[at] = why
    return aside


def raw_lines(path: Path) -> List[bytes]:
    """A .jsonl file's non-blank lines as bytes, each with its newline. Split as
    bytes: str.splitlines() also splits on U+2028 and others inside a vote."""
    return [r for r in path.read_bytes().splitlines(keepends=True) if r.strip()]


def _file(repo_root: Path) -> Path:
    return repo_root / ".windycivi" / "errors" / SET_ASIDE_FILE


def _identity(vote: dict) -> Tuple[str, str]:
    return (str(vote.get("dedupe_key") or ""), vote_substance(vote))


def set_aside_already(repo_root: Path, bill: Path) -> Set[Tuple[str, str]]:
    """(dedupe_key, substance) of every vote set aside for `bill`, any route."""
    name = str(bill.relative_to(repo_root))
    seen = set()
    for row in read_lines(_file(repo_root)):
        if row.get("bill") == name:
            seen.add(_identity(json.loads(row["line"]).get("vote_event") or {}))
    return seen


def write(repo_root: Path, bill: Path, route: str, raws: Iterable[Tuple[bytes, dict]],
          first_seen: Optional[str], source: Optional[Path] = None) -> int:
    """Append (log line bytes, why) pairs to SET_ASIDE_FILE, in order. Returns how many."""
    assert route in ROUTES
    rows = []
    for raw, why in raws:
        row = {"bill": str(bill.relative_to(repo_root)), "route": route}
        if source is not None:
            row["from"] = str(source.relative_to(repo_root))
        row.update(why)
        row["night"] = first_seen
        row["line"] = (raw[:-1] if raw.endswith(b"\n") else raw).decode("utf-8")  # all but its newline
        rows.append(row)
    _append(_file(repo_root), rows, "vote_event", keep_order=True)
    return len(rows)


def say(bill: Path, count: int, route: str) -> None:
    where = {"filed": "from tonight's scrape", "took_placeholder": "from earlier nights",
             "folded": "from its placeholder folder"}[route]
    print(
        f"   ⚠️  {bill.name}: {count} vote line(s) {where} set aside, not the bill's "
        f"(dated before the session's start, and before the bill's first action or it has none; "
        f".windycivi/errors/{SET_ASIDE_FILE})"
    )


def filter_filed(repo_root: Path, bill: Path, lines: List[dict], starts: Dict[str, str],
                 first_seen: Optional[str], find_vote) -> List[dict]:
    """Tonight's lines for the real bill `bill`, less the votes that aren't its:
    those why_not sets aside that aren't in its log yet (`find_vote(log lines, vote)`
    is None; a vote the log already has stays the log rules' business). They go to
    SET_ASIDE_FILE, once per (dedupe_key, substance)."""
    start = session_start(starts, bill.parent.parent.name) if lines else None
    if not start:
        return lines
    first = first_action(bill / "metadata.json")
    why = [why_not(line.get("vote_event") or {}, start, first) for line in lines]
    if not any(why):
        return lines
    existing = read_lines(bill / "vote_event_logs.jsonl")
    kept, aside = [], []
    for line, reason in zip(lines, why):
        if reason and find_vote(existing, line.get("vote_event") or {}) is None:
            aside.append((line, reason))
        else:
            kept.append(line)
    if aside:
        done = set_aside_already(repo_root, bill)
        new = []
        for line, why in aside:
            key = _identity(line.get("vote_event") or {})
            if key not in done:
                done.add(key)
                new.append(((dumps(line) + "\n").encode("utf-8"), why))
        if new:
            write(repo_root, bill, "filed", new, first_seen)
            say(bill, len(new), "filed")
    return kept
