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
  earlier nights are checked, and so is tonight's correction of a vote whose
  earlier lines are all set aside (on that night tonight's scrape is filed against
  the placeholder's log, so a changed version is logged as a correction). Tonight's
  other lines were checked as they were filed.
- "folded": a placeholder folder folded into the bill spelled differently.

On every route, a version already recorded for the bill (same dedupe_key and
substance) isn't recorded again, in the same batch or a later one: the file holds
each version once (a version the placeholder went back to is recorded the first
time only; the log line it came from still leaves the log).

Surveyed 2027-01-02 on every data repo: the rule sets aside 0 of the 98,742 votes on
real bills and 0 of usa-119's 157 folded votes, and all 746 of IA's. Votes that
come first pass: they're dated after the bill's first action or inside the session.
Known limit: a wrong vote dated inside the session passes.

The check uses what the bill has when the vote is filed: a vote set aside that comes
back after its bill gains an earlier action, so that it now passes, is filed as new.
A session with no start date, or a scrape with no jurisdiction file, sets nothing
aside; the run log says so once. So does a vote with no date.

backfill_logs.py doesn't apply the rule: a backfill rebuilds the logs as they were.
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


class NoFile(dict):
    """The starts of a scrape with no jurisdiction file: none, said apart in the log."""


def new_run() -> None:
    """A run starts (process_and_save): say each session with no start date once more."""
    _said.clear()


def _day(value: Any) -> Optional[str]:
    """The YYYY-MM-DD a date or time starts with, or None."""
    text = str(value or "")
    return text[:10] if re.match(r"\d{4}-\d{2}-\d{2}", text) else None


def starts_of(jurisdiction: Optional[dict]) -> Dict[str, str]:
    """Session identifier -> start date (YYYY-MM-DD), from a jurisdiction file's
    contents (None: there is no file, NoFile). Sessions with no start date are left out."""
    if jurisdiction is None:
        return NoFile()
    starts = {}
    for session in (jurisdiction or {}).get("legislative_sessions") or []:
        start = _day(session.get("start_date"))
        if session.get("identifier") and start:
            starts[session["identifier"]] = start
    return starts


def session_starts(input_folder: Union[str, Path]) -> Dict[str, str]:
    """starts_of the scrape's jurisdiction file (the one .windycivi/sessions.json is
    made from, utils/file_utils.py); NoFile when there is none."""
    files = sorted(Path(input_folder).glob("jurisdiction_*.json"))
    if not files:
        return NoFile()
    with open(files[0], "r", encoding="utf-8") as f:
        return starts_of(json.load(f))


def session_start(starts: Dict[str, str], session: str) -> Optional[str]:
    """The session's start, or None; the first time a run finds none, it says so."""
    if session not in starts:
        if isinstance(starts, NoFile):
            if "" not in _said:
                _said.add("")
                print("   ℹ️  The scrape has no jurisdiction file: votes dated before their bill aren't checked")
        elif session not in _said:
            _said.add(session)
            print(
                f"   ℹ️  Session {session} has no start date in the scrape's jurisdiction file: "
                "votes dated before their bill aren't checked"
            )
    return starts.get(session)


def first_action(metadata_file: Path) -> Optional[str]:
    """The bill's earliest action date (metadata.json); None when it has no actions,
    "" when none of its actions has a date."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        actions = json.load(f).get("actions") or []
    dates = sorted(d for d in (_day(a.get("date")) for a in actions) if d)
    return dates[0] if dates else (None if not actions else "")


def why_not(vote: dict, start: Optional[str], first: Optional[str]) -> Optional[dict]:
    """Why the vote isn't the bill's (a dict for SET_ASIDE_FILE), or None. `start`
    is the session's start, `first` the bill's first action (first_action: None
    for no actions, "" for no dated ones)."""
    voted = _day(vote.get("start_date"))
    # A vote with no date, or one that isn't a date, can't be placed: it stays the bill's.
    if not start or voted is None or voted >= start:
        return None
    if not first:
        reason = "before_session_no_actions" if first is None else "before_session_no_action_dates"
        return {"reason": reason, "vote_date": voted, "session_start": start, "first_action": None}
    if voted < first:
        return {"reason": "before_session_and_first_action", "vote_date": voted,
                "session_start": start, "first_action": first}
    return None


def earlier_lines_to_set_aside(
    lines: List[dict], metadata_file: Path, start: Optional[str], first_seen: Optional[str]
) -> Dict[int, dict]:
    """Which of a placeholder folder's lines aren't the bill's: index -> why. Lines
    from earlier nights (first_seen isn't this run's) that why_not sets aside, and
    tonight's lines under an id whose earlier lines are all set aside, when why_not
    sets them aside too: tonight's scrape was filed against the placeholder's log, so
    a changed version of such a vote was logged as its correction. When any earlier
    line of the id stays (its vote was the bill's), tonight's correction stays with
    it, and the log rules go on from there: either way the vote ends up in one
    place. Tonight's other lines are the bill's own scrape, checked as they were
    filed. Nothing without a run stamp."""
    if not start or first_seen is None:
        return {}
    first = first_action(metadata_file)
    aside, earlier = {}, {}
    for at, line in enumerate(lines):
        if line.get("first_seen") != first_seen:
            why = why_not(line.get("vote_event") or {}, start, first)
            if why:
                aside[at] = why
            if line.get("id") is not None:
                earlier.setdefault(line.get("id"), []).append(at)
    for at, line in enumerate(lines):
        ats = earlier.get(line.get("id"))
        if line.get("first_seen") == first_seen and ats and all(a in aside for a in ats):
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


def identity(vote: dict) -> Tuple[str, str]:
    return (str(vote.get("dedupe_key") or ""), vote_substance(vote))


def set_aside_already(repo_root: Path, bill: Path) -> Set[Tuple[str, str]]:
    """(dedupe_key, substance) of every vote set aside for `bill`, any route. A line
    that doesn't read (an interrupted write; _append starts the next one on a fresh
    line) is skipped with a ::warning:: and stays as it is: the night goes on, and
    a vote it held may be recorded once more."""
    path = _file(repo_root)
    if not path.exists():
        return set()
    name = str(bill.relative_to(repo_root))
    seen = set()
    for n, raw in enumerate(path.read_bytes().split(b"\n"), 1):
        if not raw.strip():
            continue
        try:
            row = json.loads(raw)
            if row.get("bill") == name:
                seen.add(identity(json.loads(row["line"]).get("vote_event") or {}))
        except (ValueError, TypeError, KeyError, AttributeError, RecursionError):
            print(f"::warning::.windycivi/errors/{SET_ASIDE_FILE} line {n} doesn't read; skipped")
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


def write_once(repo_root: Path, bill: Path, route: str, lines: List[dict], raws: List[bytes],
               why: Dict[int, dict], first_seen: Optional[str], source: Optional[Path] = None) -> int:
    """Record the lines at `why`'s indexes (`lines` parsed, `raws` their bytes), in
    order, each version once: one already recorded for the bill, or earlier in this
    batch, is skipped. Returns how many were written."""
    done = set_aside_already(repo_root, bill)
    pairs = []
    for at in sorted(why):
        key = identity(lines[at].get("vote_event") or {})
        if key not in done:
            done.add(key)
            pairs.append((raws[at], why[at]))
    return write(repo_root, bill, route, pairs, first_seen, source)


def say(bill: Path, count: int, route: str) -> None:
    where = {"filed": "from tonight's scrape", "took_placeholder": "in the placeholder folder it took",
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
    SET_ASIDE_FILE, once per (dedupe_key, substance). len(lines) - len(returned) of
    tonight's votes aren't logged."""
    if first_seen is None:  # no run stamp, no check (as earlier_lines_to_set_aside): every "night" is a stamp
        return lines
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
            key = identity(line.get("vote_event") or {})
            if key not in done:
                done.add(key)
                new.append(((dumps(line) + "\n").encode("utf-8"), why))
        if new:
            write(repo_root, bill, "filed", new, first_seen)
            say(bill, len(new), "filed")
    return kept
