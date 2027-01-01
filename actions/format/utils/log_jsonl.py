"""
Per-bill JSON Lines logs: bills/{bill_id}/action_logs.jsonl and vote_event_logs.jsonl.

Purpose: every night's scrape is the whole dataset, so these files mark what is
NEW. They are append-only. A night's new actions and votes are added to the end
of each bill's files, in the order we first saw them, and existing lines are
never edited, reordered or removed. So `git diff` of a night's commit lists
exactly the bills with new activity, and the added lines are exactly the new
entries.

The one exception: a one-time relabel of renamed vote keys
(relabel_vote_keys.py), in vote logs only, one commit per repo, listed in
.windycivi/relabels/, changes dedupe_key and id on the renamed votes' lines;
line order and first_seen are unchanged. A reader diffing for new lines should
skip a relabel commit.

Before this, every action and vote was its own file under bills/{id}/logs/,
plus a symlink to it under sessions/{session}/logs/. `convert_repo()` folds that
old layout into this one.

One line, action_logs.jsonl:

    {"id": "20250114T210515Z.classification.introduction.upper",
     "first_seen": "2026-09-29T10:33:32+00:00",
     "chamber": "upper",
     "action": {...exactly the object the old per-action file held, including
                occurred_at (the government's date) and the bill's sources...},
     "bill_id": "SF0015"}

One line, vote_event_logs.jsonl:

    {"id": "20250205T173055Z_vote_event_fail",
     "first_seen": "2026-09-29T10:33:32+00:00",
     "chamber": "upper",
     "vote_event": {...the OpenStates vote event as published...},
     "bill_id": "SF0001"}

- `id` is the old filename without ".json", so converted entries keep the names
  readers already know. When two different entries in one file would get the same
  id (the old layout silently overwrote one of them), the second gets a short hash
  suffix.
- `first_seen` is when the scrape that first contained the entry was committed to
  the raw scraper repo, not the formatter's run time, so a backfill from the raw
  history gets the right date; on a line repeating a wording the source went back
  to, the night it came back. null when unknown (converted entries we have no
  record for).
- `chamber` is the plain value from the "~{"classification": "lower"}" string
  beside it, for readers that can't decode that.

Duplicates: an action is the same action when its date, description (ignoring
whitespace, since some scrapers start emitting line breaks inside descriptions)
and chamber match. A vote is the same vote when both carry the scraper's
`dedupe_key` (Open States' own identity for a roll call; IL's is the roll call's
PDF) and it matches, and never when both carry different ones; otherwise when its
roll-call identifier, day and motion match (scrapers reuse identifiers across
votes; see vote_keys), or, failing that, its date, motion, chamber and counts match. A vote seen again
with different substance (result, counts, member votes, motion) is a correction:
it is appended as a new line with the same id, and readers take the last line
for each id.
"""

from __future__ import annotations

import hashlib
import bisect
import json
import re
from datetime import datetime
from pathlib import Path
from typing import Any, Iterable, Optional, Union

ACTION_LOG_FILE = "action_logs.jsonl"
VOTE_EVENT_LOG_FILE = "vote_event_logs.jsonl"
LEGACY_LOG_DIR = "logs"

# Same set the old per-file writer used to choose the dotted filename form.
TRACKER_CLASSIFICATIONS = {
    "introduction",
    "passage",
    "executive-receipt",
    "became-law",
}

# The fields that make a vote what it is. A change in anything else (source URL
# format, roll-call number filled in later, the scraper's internal bill UUID,
# bill_action wording) is not a correction worth a new line.
_VOTE_SUBSTANCE = ("start_date", "motion_text", "motion_classification", "organization", "result", "counts", "votes")

_TS_PREFIX = re.compile(r"^(\d{8}T\d{6}Z)")


# --------------------------------------------------------------------------
# Small helpers. Kept local so this module stands alone and the conversion
# script can use it without the rest of actions/format.
# --------------------------------------------------------------------------


def format_timestamp(date_str: Optional[str]) -> Optional[str]:
    """ISO 8601 -> YYYYMMDDTHHMMSSZ, or None if it can't be parsed."""
    if not date_str:
        return None
    try:
        return datetime.fromisoformat(date_str).strftime("%Y%m%dT%H%M%SZ")
    except Exception:
        return None


def _slugify(text: str, max_length: int = 100) -> str:
    text = text.lower()
    text = re.sub(r"[^\w\s]", "", text)
    text = re.sub(r"\s+", "_", text)
    return text.strip("_")[:max_length]


def chamber_of(org_id: Any) -> Optional[str]:
    """'~{"classification": "lower"}' -> 'lower'; None when there isn't one."""
    if isinstance(org_id, str) and "classification" in org_id:
        try:
            return json.loads(org_id.lstrip("~")).get("classification")
        except Exception:
            pass
    return None


def _squash(text: Any) -> str:
    return re.sub(r"\s+", " ", str(text or "")).strip()


def _short_hash(value: Any) -> str:
    return hashlib.sha1(json.dumps(value, sort_keys=True, ensure_ascii=False).encode()).hexdigest()[:8]


def dumps(line: dict[str, Any]) -> str:
    return json.dumps(line, ensure_ascii=False)


# --------------------------------------------------------------------------
# Identity
# --------------------------------------------------------------------------


def action_key(action: dict[str, Any]) -> tuple:
    """What makes two log actions the same action (the `action` object of a line)."""
    return (action.get("occurred_at"), _squash(action.get("description")), action.get("jurisdiction_id"))


def vote_keys(vote: dict[str, Any]) -> tuple[Optional[tuple], tuple]:
    """(identifier key or None, fallback key). Two votes are the same vote when
    both have an identifier key and they match, or when their fallback keys match.

    The identifier key is the roll-call identifier plus the day and motion,
    because scrapers reuse one identifier across different votes: VA puts the
    bill's document number ("26200060D") on every procedural entry ("Presented",
    "Laid on Clerk's Desk", same day), and MT gives a committee vote and the later
    floor vote the same id ("2025-SB 80-562"). With the identifier alone those
    were read as one vote, re-logged as a "correction" every night (51,535 VA
    lines in the backfill). Within one identifier, date and motion, a change in
    counts or member votes is still a correction. The day, not the time: Congress
    corrected a Senate vote from 09:40 to 21:40 (roll call 119-2 #182), and with the
    full time the correction was logged as a second vote.

    The fallback includes the counts because date + motion + chamber alone is not
    unique: PA HB 1549 had two committee roll calls on one tabling motion at the
    same time (roll calls 649 and 650).
    """
    identifier = (vote.get("identifier") or "").strip()
    motion = _squash(vote.get("motion_text"))
    id_key = (identifier, str(vote.get("start_date") or "")[:10], motion) if identifier else None
    counts = sorted((c.get("option"), c.get("value")) for c in vote.get("counts") or [])
    fallback = (vote.get("start_date"), motion, vote.get("organization"), tuple(counts))
    return id_key, fallback


def vote_substance(vote: dict[str, Any]) -> str:
    """The parts of a vote whose change counts as a correction, normalized so a
    reordering of voter rows or counts is not a change."""
    norm = {}
    for field in _VOTE_SUBSTANCE:
        value = vote.get(field)
        if field in ("counts", "votes") and isinstance(value, list):
            value = sorted(value, key=lambda r: json.dumps(r, sort_keys=True))
        if field == "motion_text":
            value = _squash(value)
        norm[field] = value
    return json.dumps(norm, sort_keys=True, ensure_ascii=False)


# --------------------------------------------------------------------------
# Building lines
# --------------------------------------------------------------------------


def legacy_action_id(action: dict[str, Any]) -> str:
    """The filename (minus .json) the old per-action writer used."""
    stamp = format_timestamp(action.get("date")) or "unknown"
    classifications = action.get("classification") or []
    if classifications and classifications[0] in TRACKER_CLASSIFICATIONS:
        return f"{stamp}.classification.{classifications[0]}.{chamber_of(action.get('organization_id')) or 'unknown'}"
    return f"{stamp}_{_slugify(action.get('description', 'no_description'))}"


def legacy_vote_id(vote: dict[str, Any]) -> str:
    """The filename (minus .json) the old per-vote writer used."""
    stamp = format_timestamp(vote.get("start_date")) or "unknown"
    result = vote.get("result", "unknown")
    if result == "pass":
        return f"{stamp}.vote_event.pass.{chamber_of(vote.get('organization')) or 'unknown'}"
    return f"{stamp}_vote_event_{_slugify(str(result))}"


def action_line(
    action: dict[str, Any],
    bill_identifier: str,
    sources: list[dict[str, Any]],
    session_id: str,
    first_seen: Optional[str],
) -> dict[str, Any]:
    """One scraped action -> one line. The `action` object keeps the exact shape
    of the old per-action files, so readers of it don't change."""
    return {
        "id": legacy_action_id(action),
        "first_seen": first_seen,
        "chamber": chamber_of(action.get("organization_id")),
        "action": {
            "description": action.get("description", "no_description"),
            "occurred_at": action.get("date", "no_date"),
            "jurisdiction_id": action.get("organization_id", "no_jurisdiction"),
            "session_id": session_id,
            "entity_type": "bill",
            "classifications": action.get("classification", []),
            "related_entities": action.get("related_entities", []),
            "sources": sources,
        },
        "bill_id": bill_identifier,
    }


def vote_event_line(vote_event: dict[str, Any], first_seen: Optional[str]) -> dict[str, Any]:
    """One scraped vote event -> one line."""
    return {
        "id": legacy_vote_id(vote_event),
        "first_seen": first_seen,
        "chamber": chamber_of(vote_event.get("organization")),
        "vote_event": vote_event,
        "bill_id": vote_event.get("bill_identifier"),
    }


# --------------------------------------------------------------------------
# Reading and appending
# --------------------------------------------------------------------------


def read_lines(path: Union[str, Path]) -> list[dict[str, Any]]:
    """Every line of a .jsonl file ([] if there is no file).

    A line that isn't valid JSON stops the run: appending after a damaged line
    would bury it, and the file is the record of what we saw.
    """
    path = Path(path)
    if not path.exists():
        return []
    lines = []
    with open(path, encoding="utf-8") as f:
        for n, raw in enumerate(f, start=1):
            if raw.strip():
                try:
                    lines.append(json.loads(raw))
                except json.JSONDecodeError as e:
                    raise ValueError(f"{path}:{n}: not valid JSON ({e})") from e
    return lines


def order_batch(lines: list[dict[str, Any]], kind: str) -> list[dict[str, Any]]:
    """One batch (one night's new entries for one bill) in the government's date
    order -- scrapers list actions in no fixed order (WY newest-first) -- so a new
    bill's history reads forwards."""
    return sorted(lines, key=lambda l: _sort_key(l, kind))


def _append(path: Path, lines: list[dict[str, Any]], kind: str, keep_order: bool = False) -> None:
    """Append one batch to the file (ordered by order_batch unless keep_order).
    Lines already in the file are never touched."""
    if not lines:
        return
    if not keep_order:
        lines = order_batch(lines, kind)
    path.parent.mkdir(parents=True, exist_ok=True)
    # A file that doesn't end in a newline (an interrupted write) would glue the
    # next line onto the last one; start on a fresh line instead.
    prefix = ""
    if path.exists() and path.stat().st_size:
        with open(path, "rb") as f:
            f.seek(-1, 2)
            if f.read(1) != b"\n":
                prefix = "\n"
    with open(path, "a", encoding="utf-8") as f:
        f.write(prefix + "".join(dumps(line) + "\n" for line in lines))


def _unique_id(line: dict[str, Any], taken: set[str], identity: Any) -> None:
    """Give `line` an id no other entry in its file has (in place): its own id if free, else the id plus
    "~" and a hash of `identity`, else (that one taken too) of `identity` and a count, until one is free.
    The hash alone isn't enough: `identity` leaves out some of what tells two votes apart (vote_keys has no
    dedupe_key), so two votes that differ only in their key got one id (NJ 221, 2027-01-01: 80 of a night's
    3,886 new votes), and the writer then took the other vote's last line for this one's."""
    if line["id"] in taken:
        base, n = line["id"], 1
        line["id"] = f"{base}~{_short_hash(identity)}"
        while line["id"] in taken:
            n += 1
            line["id"] = f"{base}~{_short_hash([identity, n])}"
    taken.add(line["id"])


def append_actions(
    bill_dir: Union[str, Path],
    new_lines: Iterable[dict[str, Any]],
    rewordings: Optional["Rewordings"] = None,
    added: Optional[list[dict[str, Any]]] = None,
    tonight: Optional[set] = None,
) -> int:
    """Append the actions not already in the bill's action_logs.jsonl. Returns how
    many, and puts the appended lines in `added` when given. Pass
    find_rewordings(previous scrape's actions, tonight's) so a reworded action is
    logged as a correction of the one it rewords (see find_rewordings). `tonight`:
    the action keys of every file of the bill in tonight's scrape, when it has more
    than one (see select_new_actions)."""
    return _append_actions_at(Path(bill_dir) / ACTION_LOG_FILE, new_lines, rewordings=rewordings, added=added,
                              tonight=tonight)


def raw_action_key(action: dict[str, Any]) -> tuple:
    """action_key() of a scraped action (OpenStates shape), as action_line() would log it."""
    return action_key({
        "occurred_at": action.get("date", "no_date"),
        "description": action.get("description", "no_description"),
        "jurisdiction_id": action.get("organization_id", "no_jurisdiction"),
    })


class Rewordings:
    """Actions the scraper reworded since the previous scrape: {new key: old key}
    (action_key()s), plus how many changed actions couldn't be paired."""

    def __init__(self) -> None:
        self.pairs: dict[tuple, tuple] = {}
        self.unpaired = 0


def find_rewordings(previous: Optional[list[dict[str, Any]]], current: list[dict[str, Any]]) -> Rewordings:
    """Which of a bill's scraped actions are rewordings of the previous scrape's.

    `previous` is the bill's actions in the previous scrape (the nightly writer
    reads them from metadata.json, which keeps the scrape's list and order;
    the backfill keeps the last version it saw), `current` tonight's. A scraper
    sometimes rewords actions it already published (MT 2026-08-10: "(H) First
    Reading" -> "(H) 1st Reading" on every past bill; KS: "Referred to Committee
    on Judiciary" -> "Referred to Senate Committee on Judiciary"), and without
    this each new wording was logged as a new action, dated that night.

    Per date and chamber, the actions pair up when (agreed 2026-11-25):
    - both scrapes have the same number of actions on that date and chamber, and
    - the actions whose wording didn't change are in the same relative order.
    The changed ones then pair slot by slot: [A, B, C] -> [A, B', C'] pairs B
    with B' and C with C'. Otherwise nothing on that date is paired and each new
    wording is logged as a new action (counted in `unpaired`). No text-similarity
    matching. A new bill (no previous) has nothing to reword.
    """
    out = Rewordings()
    if not previous:
        return out

    def by_slot(actions):
        groups: dict[tuple, list[tuple]] = {}
        for a in actions:
            groups.setdefault((a.get("date"), a.get("organization_id")), []).append(raw_action_key(a))
        return groups

    before, now = by_slot(previous), by_slot(current)
    for slot, new_keys in now.items():
        old_keys = before.get(slot, [])
        old_set, new_set = set(old_keys), set(new_keys)
        changed_new = [k for k in new_keys if k not in old_set]
        if not changed_new:
            continue
        changed_old = [k for k in old_keys if k not in new_set]
        same_order = [k for k in old_keys if k in new_set] == [k for k in new_keys if k in old_set]
        if len(old_keys) == len(new_keys) and same_order and len(changed_old) == len(changed_new):
            out.pairs.update(zip(changed_new, changed_old))
        elif old_keys:
            out.unpaired += len(changed_new)
    return out


def latest_keys(lines: Iterable[dict[str, Any]]) -> dict[str, tuple]:
    """{id: action_key of that id's last line}: the wording readers take as current."""
    return {line.get("id"): action_key(line.get("action") or {}) for line in lines}


def select_new_actions(
    seen: set,
    taken: set,
    new_lines: Iterable[dict[str, Any]],
    rewordings: Optional[Rewordings] = None,
    id_of: Optional[dict[tuple, str]] = None,
    latest_of: Optional[dict[str, tuple]] = None,
    tonight: Optional[set] = None,
) -> list[dict[str, Any]]:
    """The lines of `new_lines` whose action isn't in `seen` (action_key()s already
    in the file), with ids made unique against `taken`. Updates both sets. The
    nightly writer and backfill_logs.py both decide "is this new?" here.

    A line that `rewordings` pairs with an action already in the file is a
    correction: it takes that action's id (`id_of`: action_key -> id of the
    file's lines, updated here), and readers show the last line per id.

    A flip back (`latest_of`: id -> key of its last line, updated here): an action
    already in the file whose id's last line has another wording, which tonight's
    scrape doesn't have, is appended again as a correction with that id. Without
    this, a wording the source went back to was never logged, and the last line
    stayed on the middle one (usa-119 H.J.Res. 223, 12-22 -> 12-29 -> 12-31; one
    Senate action in each of 33 bills). A and B both in tonight's scrape: nothing is added.
    "Tonight's scrape" is every file of the bill in it (`tonight`: their action_key()s; the
    keys of `new_lines` are always in it). Two copies of one bill that word an action
    differently (leftovers of a failed scrape, scrape.sh) would otherwise each see the
    other's wording as gone, and add a line for both every night."""
    to_add = []
    pairs = rewordings.pairs if rewordings else {}
    new_lines = list(new_lines)
    tonight = {action_key(line["action"]) for line in new_lines} | (tonight or set())
    for line in new_lines:
        key = action_key(line["action"])
        if key in seen:
            old_id = id_of.get(key) if id_of is not None else None
            latest = latest_of.get(old_id) if latest_of is not None and old_id is not None else None
            if latest is not None and latest != key and latest not in tonight:
                line["id"] = old_id  # the source went back to this wording: it is current again
                latest_of[old_id] = key
                to_add.append(line)
            continue
        seen.add(key)
        old_id = id_of.get(pairs[key]) if id_of is not None and key in pairs else None
        if old_id is not None:
            line["id"] = old_id  # a rewording keeps the id of the action it rewords
        else:
            _unique_id(line, taken, key)
        if id_of is not None:
            id_of[key] = line["id"]
        if latest_of is not None:
            latest_of[line["id"]] = key
        to_add.append(line)
    return to_add


def _append_actions_at(
    path: Path,
    new_lines: Iterable[dict[str, Any]],
    keep_order: bool = False,
    rewordings: Optional["Rewordings"] = None,
    added: Optional[list[dict[str, Any]]] = None,
    tonight: Optional[set] = None,
) -> int:
    existing = read_lines(path)
    seen = {action_key(line.get("action") or {}) for line in existing}
    taken = {line.get("id") for line in existing}
    id_of = {action_key(line.get("action") or {}): line.get("id") for line in existing}
    to_add = select_new_actions(seen, taken, new_lines, rewordings, id_of, latest_keys(existing), tonight)
    _append(path, to_add, "action", keep_order)
    if added is not None:
        added.extend(to_add)
    return len(to_add)


# `dedupe_key`s that are a vote's place in a list, not an identity: CA's is the bill's vote
# page plus `#0`, `#1`... and the numbers move when a vote is added or dropped (AB 1685 `#6`
# was "Set For Hearing" on 06-30, later "Placed on suspense file" on 08-03). Readers skip the
# same keys (POSITIONAL_DEDUPE_KEYS in actions/govbot/src/logs_jsonl.rs).
POSITIONAL_DEDUPE_KEYS = ("leginfo.legislature.ca.gov/faces/billVotesClient.xhtml",)


def _dedupe_key(vote: dict[str, Any]) -> str:
    key = str(vote.get("dedupe_key") or "").strip()
    return "" if any(p in key for p in POSITIONAL_DEDUPE_KEYS) else key


def _key_form(key: str) -> str:
    """A dedupe_key's form: its website for a URL, else "" (NC's "[H]-285")."""
    _, sep, rest = key.partition("://")
    return re.split(r"[/?#]", rest, maxsplit=1)[0].lower() if sep else ""


def _find_vote(existing: list[dict[str, Any]], vote: dict[str, Any]) -> Optional[dict[str, Any]]:
    """The last line recording the same vote, or None. Two votes that both carry a
    `dedupe_key` are the same exactly when it matches: IL's 2026-12-05 re-scrape
    renamed committee motions ("Executive" -> "Do Pass"), and matched on the motion
    7,082 corrections were logged as second votes. Two different keys of one form are
    two votes (IL HB 4340: two committee roll call PDFs of a day with equal counts); a
    key that changed form is the scraper renaming its keys (NC moved from `[H]-285` to
    the transcript's URL), and the vote is matched as before. Readers apply the same
    rule (actions/govbot/src/logs_jsonl.rs, vote_identity)."""
    key = _dedupe_key(vote)
    identifier, fallback = vote_keys(vote)
    for line in reversed(existing):
        other = line.get("vote_event") or {}
        other_key = _dedupe_key(other)
        if key and other_key:
            if key == other_key:
                return line
            if _key_form(key) == _key_form(other_key):
                continue
        other_id, other_fallback = vote_keys(other)
        if (identifier and other_id and identifier == other_id) or fallback == other_fallback:
            return line
    return None


def _day(vote: dict[str, Any]) -> str:
    return str(vote.get("start_date") or "")[:10]


def _under_key(existing: list[dict[str, Any]], key: str) -> list[dict[str, Any]]:
    return [line for line in existing if _dedupe_key(line.get("vote_event") or {}) == key]


def _substance(v: dict[str, Any], known: Optional[dict[int, str]]) -> str:
    """vote_substance(v), from `known` (tonight's, by vote object, computed once per select_new_votes call)
    when it has it."""
    got = known.get(id(v)) if known else None
    return got if got is not None else vote_substance(v)


def _added_day(key: str, other_key: str, vote: dict[str, Any], existing: list[dict[str, Any]],
               tonight: list[dict[str, Any]], twins: bool = True, known: Optional[dict[int, str]] = None) -> bool:
    """Whether `key` looks like the logged `other_key` after the scraper added the vote's own start day to it:
    `key` is `other_key` plus "_" and that day. NJ's scraper did this in 2026-12
    ("S1379_upper_Reported_favorably_out_of_committee_SLA" became "..._SLA_2026-02-05"), some votes corrected
    in the same scrape. Only that way round: a key that lost a day could be an undated key naming a vote of
    another day. Not when:
    - a logged line under `other_key` is of another day: NJ's undated key sometimes named roll calls of
      different days (S3612, 06-24 and 06-28);
    - `other_key` is still in tonight's scrape (`tonight`, every vote it holds for the bill): two roll calls;
    - another of tonight's votes, under another key, is identical to the logged vote's newest version: that
      one is the logged vote renamed (NJ's `_2` twins: A4071, A4077, A6319), and this one a new roll call.
    A corrected `vote` (not identical to the logged one) is taken only when it is the same motion in the same
    chamber and tonight holds no twin of `key` (`key` plus a separated part, as NJ's `_2`): with a twin, which
    of the two is the old vote corrected can't be told from the keys (the twin may be it, also corrected), and
    a new motion under a dated key is a new roll call in a partial scrape.
    With twins=False the two twin tests are left out (_ambiguous_rename: which votes would be the rename but
    for each other)."""
    day = _day(vote)
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", day) or key != other_key + "_" + day:
        return False
    old = _under_key(existing, other_key)
    if not old or any(_day(line.get("vote_event") or {}) != day for line in old):
        return False
    if any(_dedupe_key(v) == other_key for v in tonight):
        return False
    newest = old[-1].get("vote_event") or {}
    substance = vote_substance(newest)
    if twins and any(_dedupe_key(v) != key and _substance(v, known) == substance for v in tonight):
        return False
    if _substance(vote, known) == substance:
        return True
    if _squash(vote.get("motion_text")) != _squash(newest.get("motion_text")) \
            or vote.get("organization") != newest.get("organization"):
        return False
    return not twins or not any(_dedupe_key(v).startswith(key) and len(_dedupe_key(v)) > len(key)
                                and not _dedupe_key(v)[len(key)].isalnum() for v in tonight)


def _added_part(key: str, other_key: str, vote: dict[str, Any], existing: list[dict[str, Any]],
                tonight: list[dict[str, Any]], twins: bool = True, known: Optional[dict[int, str]] = None) -> bool:
    """Whether `key` looks like the logged `other_key` after the scraper added a part to it (PR, 2026-12-29:
    "...measures#29083" became "...#29083-0003"). All of:
    - `key` is `other_key` plus a part that starts with a separator ("-", "_", "#"...), not a letter or digit:
      neighbouring roll calls have keys of one form that differ in the middle (RI's votereport.asp?id=22710 and
      22716, checked at the source; PA's committee rollcallid=1628 and 1629), and "id=2271" isn't "id=22710".
      Only that way round: no scraper has been seen shortening its keys;
    - `other_key` is gone from tonight's scrape (`tonight`, every vote it holds for the bill): two real roll
      calls with identical substance are both in it (RI's votereport.asp?id=22710 and 22716);
    - its newest logged version is identical to `vote` (vote_substance), and every line under it is of the
      vote's day, so a key that named votes of two days is never taken for one;
    - no vote of tonight under another key is identical to it, so two new votes never look like one old one
      (a scrape that holds `key` twice is still one vote). twins=False leaves this one out.
    """
    if not key.startswith(other_key) or len(key) == len(other_key) or key[len(other_key)].isalnum():
        return False
    if any(_dedupe_key(v) == other_key for v in tonight):
        return False
    old = _under_key(existing, other_key)
    if not old or any(_day(line.get("vote_event") or {}) != _day(vote) for line in old):
        return False
    substance = vote_substance(old[-1].get("vote_event") or {})
    if _substance(vote, known) != substance:
        return False
    return not twins or not any(_dedupe_key(v) != key and _substance(v, known) == substance for v in tonight)


def _rule(key: str, other_key: str, vote: dict[str, Any], existing: list[dict[str, Any]],
          tonight: list[dict[str, Any]], twins: bool = True, known: Optional[dict[int, str]] = None) -> Optional[str]:
    if _added_day(key, other_key, vote, existing, tonight, twins, known):
        return "added_day"
    if _added_part(key, other_key, vote, existing, tonight, twins, known):
        return "added_part"
    return None


def _ambiguity_context(existing: list[dict[str, Any]], tonight: list[dict[str, Any]]) -> dict[str, Any]:
    """What _ambiguous_rename needs, built once per vote (not once per logged key): tonight's votes by key, their
    keys sorted (for a prefix search), and the keys logged before tonight. Lines select_new_votes added tonight
    hold tonight's own vote objects: they aren't "logged before"."""
    mine = {id(v) for v in tonight}
    by_key: dict[str, list[dict[str, Any]]] = {}
    for v in tonight:
        by_key.setdefault(_dedupe_key(v), []).append(v)
    return {"by_key": by_key, "keys": sorted(k for k in by_key if k),
            "logged": {_dedupe_key(line.get("vote_event") or {}) for line in existing if id(line.get("vote_event")) not in mine}}


def _ambiguous_rename(existing: list[dict[str, Any]], vote: dict[str, Any], other_key: str,
                      tonight: list[dict[str, Any]], context: Optional[dict[str, Any]] = None,
                      known: Optional[dict[int, str]] = None) -> Optional[list[str]]:
    """Tonight's keys (sorted) that would each be `other_key` renamed but for the other: two or more of
    tonight's votes, not logged before tonight, that a rule takes with its twin tests left out, `vote` one of
    them (NJ's A4071 upper: "..._3RDG_FINAL_PASSAGE" and tonight both "..._2026-03-23" and "..._2026-03-23_2",
    identical). None if `vote` isn't one of two or more. Which is the rename, and which a second roll call,
    is for a person to decide (the relabel leaves these alone).
    Both rules need `other_key` plus a separator, so only tonight's keys with that prefix are looked at (a
    prefix search): a night that renames every key of a big bill stays as quick as main."""
    ctx = context or _ambiguity_context(existing, tonight)
    keys, at = ctx["keys"], bisect.bisect_left(ctx["keys"], other_key)
    candidates = []
    while at < len(keys) and keys[at].startswith(other_key):
        k = keys[at]
        if len(k) > len(other_key) and not k[len(other_key)].isalnum() and k not in ctx["logged"]:
            candidates.append(k)
        at += 1
    if len(candidates) < 2 or _dedupe_key(vote) not in candidates:
        return None
    new = [v for k in candidates for v in ctx["by_key"][k]]
    if any(_rule(_dedupe_key(v), other_key, v, existing, tonight, known=known) for v in new):
        return None  # one of them is the rename by the rules themselves (A6319: the one identical to the old vote)
    found = sorted({_dedupe_key(v) for v in new if _rule(_dedupe_key(v), other_key, v, existing, tonight, False, known)})
    return found if len(found) > 1 and _dedupe_key(vote) in found else None


def _likely_rename(existing: list[dict[str, Any]], vote: dict[str, Any],
                   tonight: list[dict[str, Any]], known: Optional[dict[int, str]] = None) -> Optional[dict[str, Any]]:
    """A "likely_rename" finding for a key that is, by _added_day or _added_part, a logged key the scraper
    renamed, or None. It marks a likely rename for the one-time relabel: the log itself is written as before
    (the new key is a new vote), so a reader reads the vote twice until the relabel. "new_keys" lists the new
    key, or, when the vote is "ambiguous" (_ambiguous_rename), every key of tonight that could be the rename."""
    key = _dedupe_key(vote)
    seen: set = set()
    context = None
    for line in reversed(existing):
        other_key = _dedupe_key(line.get("vote_event") or {})
        if not other_key or other_key == key or other_key in seen:
            continue
        seen.add(other_key)
        # Both rules, and so an ambiguity, need `key` to be `other_key` plus a separated part: a cheap test
        # first, so a night that renames every key of a big bill stays as quick as main.
        if len(key) <= len(other_key) or not key.startswith(other_key) or key[len(other_key)].isalnum():
            continue
        rule, keys = _rule(key, other_key, vote, existing, tonight, known=known), [key]
        if rule is None:
            context = context or _ambiguity_context(existing, tonight)
            keys = _ambiguous_rename(existing, vote, other_key, tonight, context, known)
            rule = _rule(key, other_key, vote, existing, tonight, False, known) if keys else None
        if rule:
            old = _under_key(existing, other_key)
            same = vote_substance(old[-1].get("vote_event") or {}) == vote_substance(vote)
            return {"kind": "likely_rename", "id": old[-1].get("id"),
                    "old_ids": list(dict.fromkeys(line.get("id") for line in old)), "old_key": other_key,
                    "new_key": key, "new_keys": keys, "rule": rule,
                    "vote": "ambiguous" if len(keys) > 1 else "identical" if same else "differs"}
    return None


def vote_key_finding(
    existing: list[dict[str, Any]],
    vote: dict[str, Any],
    match: Optional[dict[str, Any]],
    tonight_keys: frozenset = frozenset(),
    tonight: Optional[list[dict[str, Any]]] = None,
    known: Optional[dict[int, str]] = None,
) -> Optional[dict[str, Any]]:
    """A sign that a state's dedupe_key stopped meaning one roll call, or None. `match` is
    what _find_vote found for `vote` in `existing`; `tonight_keys` are the keys in tonight's
    scrape of the bill, and `tonight` its votes (the whole scrape; None where only some are
    known). Two signs, each seen once (the next night the key matches its own line):
    - "renamed_key": a new key of the same form as a logged one, on an identical vote, and
      the old key is gone from tonight's scrape. The scraper renamed its keys on the same
      website (http to https, a path change), and readers would read the vote twice
      (different keys of one form are two votes). Two real votes with identical substance
      would both be in tonight's scrape, so they are not taken for a rename.
    - "likely_rename": with the whole scrape (`tonight`), a key a logged one became by
      _added_day or _added_part (NJ's dated keys, PR's "-000N"). The finding also has "rule"
      ("added_day" or "added_part"), "vote" ("identical", "differs", or "ambiguous": two or
      more of tonight's keys could be the rename, all in "new_keys", one finding each),
      "old_ids" (every id under the old key) and, once select_new_votes has given the line
      one, "new_id" (only a hint: main's ids leave the key out, so it can equal an old id; the
      new line is the first under (new_key) of that night). A
      one-time relabel of the log fixes it (BillGuards keeps every one in
      .windycivi/vote_key_renames.jsonl). Either way the vote is logged as main logs it.
    - "key_names_another_vote": the key matched a logged vote of another day, motion and
      counts. The key is a place in a list that moved (CA's "#6"; NY's holds "Vote N", the
      vote's place among the day's), and the correction merges two votes. A move within
      one day is not caught: a same-day motion and count change is also how real
      corrections look (IL renamed motions, NY fixed member lists).
    """
    key = _dedupe_key(vote)
    if not key:
        return None
    if match is None:
        # tonight is None where only part of the scrape is known (no caller passes findings then today).
        likely = _likely_rename(existing, vote, tonight, known) if tonight is not None else None
        if likely is not None:
            return likely
        substance = vote_substance(vote)
        for line in existing:
            other = line.get("vote_event") or {}
            other_key = _dedupe_key(other)
            if other_key and other_key != key and other_key not in tonight_keys \
                    and _key_form(other_key) == _key_form(key) and vote_substance(other) == substance:
                return {"kind": "renamed_key", "id": line.get("id"), "old_key": other_key, "new_key": key}
        return None
    other = match.get("vote_event") or {}
    day = lambda v: str(v.get("start_date") or "")[:10]
    counts = lambda v: sorted(json.dumps(c, sort_keys=True) for c in v.get("counts") or [])
    if _dedupe_key(other) == key and day(other) != day(vote) and _squash(other.get("motion_text")) != _squash(vote.get("motion_text")) and counts(other) != counts(vote):
        return {"kind": "key_names_another_vote", "id": match.get("id"), "key": key,
                "was": f"{day(other)} {_squash(other.get('motion_text'))}", "now": f"{day(vote)} {_squash(vote.get('motion_text'))}"}
    return None


def _vote_identity(vote: dict[str, Any]) -> Optional[tuple]:
    key = _dedupe_key(vote)
    if key:
        return ("document", key)
    identifier = str(vote.get("identifier") or "").strip()
    day = str(vote.get("start_date") or "").strip()[:10]
    if identifier and len(day) == 10:
        return ("identifier", identifier, day, _squash(vote.get("motion_text")))
    return None


def read_votes(path: Union[str, Path]) -> list[dict[str, Any]]:
    """Each roll call in a vote_event_logs.jsonl once, as its newest version, in the order
    the roll calls first appeared. The newest line per id, and also one roll call when two
    ids share a dedupe_key, or an identifier, day and motion (see _find_vote); two keys of
    one form under one id stay two. The same reading as the govbot CLI
    (actions/govbot/src/logs_jsonl.rs, read_jsonl): use it, not "distinct ids", to count votes."""
    return read_votes_of(read_lines(path))


def read_votes_of(lines: Iterable[dict[str, Any]]) -> list[dict[str, Any]]:
    """read_votes on lines already read (in file order)."""
    votes: list[dict[str, Any]] = []
    identities: list[Optional[tuple]] = []
    index_of: dict[str, int] = {}
    identity_of: dict[tuple, int] = {}
    for line in lines:
        vote = line.get("vote_event") or {}
        line_id = line.get("id")
        identity = _vote_identity(vote)
        at = index_of.get(line_id) if line_id is not None else None
        if at is not None and identities[at] and identity and identities[at][0] == identity[0] == "document" \
                and identities[at] != identity and _key_form(identities[at][1]) == _key_form(identity[1]):
            at = None  # two documents of one form: two roll calls (IL HB 4340)
        if at is None and identity is not None:
            at = identity_of.get(identity)
        if at is None:
            at = len(votes)
            votes.append(vote)
            identities.append(identity)
        votes[at] = vote
        if line_id is not None:
            index_of[line_id] = at
        if identity is not None:
            identity_of[identity] = at
            identities[at] = identity
    return votes


def append_votes(
    bill_dir: Union[str, Path],
    new_lines: Iterable[dict[str, Any]],
    state: Optional[str] = None,
    findings: Optional[list[dict[str, Any]]] = None,
    relabelled: Optional[dict[str, dict[str, str]]] = None,
) -> int:
    """Append new votes and corrections to the bill's vote_event_logs.jsonl.

    `new_lines` is every vote tonight's scrape holds for the bill, in one call
    (see select_new_votes for why). A vote whose last line matches tonight's
    scrape is skipped; one that changed is appended again under the same id (a
    correction). Returns how many lines were added. Signs that a dedupe_key changed
    meaning (vote_key_finding) go to `findings` when given. With `relabelled` ({bill path:
    {old_key: new_key}}, BillGuards.relabelled), a line added under a relabelled old key is
    also a "relabelled_key_returned" finding. Neither changes what is written.
    """
    return _append_votes_at(Path(bill_dir) / VOTE_EVENT_LOG_FILE, new_lines, state=state, findings=findings,
                            relabelled=relabelled)


def _bill_path(path: Path) -> str:
    """The bill folder of a log file, from the repo's root (country:us/state:nj/sessions/222/bills/S1379)."""
    parts = Path(path).resolve().parent.parts
    start = next((i for i, part in enumerate(parts) if part.startswith("country:")), len(parts) - 1)
    return "/".join(parts[start:])


def _returned(existing: list[dict[str, Any]], to_add: list[dict[str, Any]], olds: dict[str, str]) -> list[dict[str, Any]]:
    """A "relabelled_key_returned" finding for each line of `to_add` under an old key the relabel renamed
    (`olds`: old_key -> new_key): readers read it as a vote of its own again. "vote" compares it with the new key's
    newest line, tonight's included: "identical", "differs", or "no_line" (the new key has none)."""
    out = []
    lines = existing + to_add
    for line in to_add:
        key = _dedupe_key(line.get("vote_event") or {})
        new_key = olds.get(key) if key else None
        if new_key is None:
            continue
        if line.get("id") in {l.get("id") for l in lines if _dedupe_key(l.get("vote_event") or {}) == new_key}:
            continue  # under the new key's id: readers read it as a version of that vote, not a vote of its own
        newest = next((l for l in reversed(lines) if _dedupe_key(l.get("vote_event") or {}) == new_key), None)
        vote = "no_line" if newest is None else (
            "identical" if vote_substance(newest["vote_event"]) == vote_substance(line["vote_event"]) else "differs")
        out.append({"kind": "relabelled_key_returned", "old_key": key, "new_key": new_key, "id": line.get("id"),
                    "bill": line.get("bill_id"), "first_seen": line.get("first_seen"), "vote": vote})
    return out


def _append_votes_at(
    path: Path,
    new_lines: Iterable[dict[str, Any]],
    keep_order: bool = False,
    state: Optional[str] = None,
    findings: Optional[list[dict[str, Any]]] = None,
    relabelled: Optional[dict[str, dict[str, str]]] = None,
) -> int:
    existing = read_lines(path)
    taken = {line.get("id") for line in existing}
    before = len(findings) if findings is not None else 0
    to_add = select_new_votes(existing, taken, new_lines, state, findings=findings)
    if findings is not None and relabelled and to_add:
        try:
            olds = relabelled.get(_bill_path(path))
            if olds:
                back = _returned(existing, to_add, olds)
                # Main's renamed_key for the same line names the same pair the other way round: the return says it.
                reversed_pairs = {(f["new_key"], f["old_key"]) for f in back}
                findings[before:] = [f for f in findings[before:] if not (
                    f.get("kind") == "renamed_key" and (f.get("old_key"), f.get("new_key")) in reversed_pairs)] + back
        except Exception as e:  # a flag only: never stops the night's writes
            print(f"::warning::{path}: returned old keys couldn't be checked ({type(e).__name__})")
    if findings:
        bill = _bill_path(path)
        for finding in findings[before:]:
            finding.setdefault("path", bill)
    _append(path, to_add, "vote_event", keep_order)
    return len(to_add)


def _append_votes_each(path: Path, lines: Iterable[dict[str, Any]], keep_order: bool = False) -> int:
    """For convert_bill: lines from logs already written (old files, then the
    backfill's), each its own night, so every version they hold is kept, in order."""
    existing = read_lines(path)
    taken = {line.get("id") for line in existing}
    to_add: list[dict[str, Any]] = []
    for line in lines:
        to_add += select_new_votes(existing + to_add, taken, [line])
    _append(path, to_add, "vote_event", keep_order)
    return len(to_add)


# Error-page titles ND's scraper has saved as a voter's name. An explicit list,
# not a pattern: add a title when another error page turns up.
_ND_ERROR_PAGES = {"Service Unavailable", "Proxy Error"}


def _nd_error_page(vote: dict[str, Any], last: Optional[dict[str, Any]]) -> bool:
    # On nights ndlegis.gov is down the scraper saves the error page's title as a
    # voter. "Service Unavailable": 5,818 versions on 6 nights, 2025-12-30 to
    # 2026-08-11 (HB 1626, 2026-01-22: "Daniel R. Vollmer" -> "Service
    # Unavailable"). "Proxy Error": 1,181 votes on 2026-08-29 and 2026-09-19.
    # Not reported to OpenStates yet; see tamara-notes/state-specific/nd.md.
    return any((row.get("voter_name") or "").strip() in _ND_ERROR_PAGES for row in vote.get("votes") or [])


def _tn_empty_roll_call(vote: dict[str, Any], last: Optional[dict[str, Any]]) -> bool:
    # The scraper sometimes saves a roll call with no voters, and the names come
    # back later: 6,787 votes, 5,839 of them on 2026-07-02 (HB 6005, 2025-01-29:
    # ['Baum', 'Boyd', ...] -> []). Not a general rule: in OK and HI the same
    # change is the scraper fixing its parsing. Not reported to OpenStates yet;
    # see tamara-notes/state-specific/tn.md.
    return not vote.get("votes") and last is not None and bool(last.get("votes"))


# Scraper failures caught per state: state code -> test(version, last logged
# version or None), True when the version is a failed scrape rather than news.
# Such a version is treated as not scraped that night. Each entry is a stopgap
# for an OpenStates scraper bug; delete it (and its test) once that's fixed.
SCRAPER_FAILURES = {
    "nd": _nd_error_page,
    "tn": _tn_empty_roll_call,
}


def select_new_votes(
    existing: list[dict[str, Any]],
    taken: set,
    new_lines: Iterable[dict[str, Any]],
    state: Optional[str] = None,
    skipped: Optional[list[dict[str, Any]]] = None,
    findings: Optional[list[dict[str, Any]]] = None,
) -> list[dict[str, Any]]:
    """The lines of `new_lines` that are new votes or corrections of a vote in
    `existing` (the file's lines, in file order). `new_lines` is everything one
    scrape holds for the bill. Ids are made unique against `taken` (updated); a
    correction takes the id of the vote it corrects. The nightly writer and
    backfill_logs.py both decide "is this new?" here.

    Readers show the last line per id, so the last line must match the scrape:
    1. If tonight's scrape holds the version that's already the vote's last line,
       log nothing. Some scrapes hold two versions of one vote (OH HB 14: one 6-0
       "Reported" vote as both pass and fail; MT: "Sen Elect Gregg Hunter" in one
       copy, "Gregg Hunter" in the other); comparing each with the last line
       logged A, B, A, B... every night (TN: 13,276 lines).
    2. Otherwise a version that differs from the last line is logged, even if it
       matches an earlier one: a real revert (DE SB 315 pass -> fail -> pass).
       Only one correction per vote per night.
    A version `SCRAPER_FAILURES[state]` flags is treated as not scraped; those go
    to `skipped` when given. Signs that a dedupe_key changed meaning
    (vote_key_finding) go to `findings`, with the bill, when given."""
    new_lines = list(new_lines)
    test = SCRAPER_FAILURES.get(state or "")
    # Which logged vote each of tonight's versions is, and tonight's substances.
    tonight = [(_find_vote(existing, l["vote_event"]), vote_substance(l["vote_event"])) for l in new_lines]
    # For findings only: what tonight's scrape holds, less the versions SCRAPER_FAILURES flags (not scraped).
    # Not built without findings, so the writer itself runs exactly as main's.
    scraped: list[dict[str, Any]] = []
    if findings is not None:
        def logged_version(m: Optional[dict[str, Any]]) -> Optional[dict[str, Any]]:
            last = next((x for x in reversed(existing) if x.get("id") == m.get("id")), None) if m else None
            return (last or {}).get("vote_event") if last else None
        scraped = [l["vote_event"] for l, (m, _) in zip(new_lines, tonight)
                   if test is None or not test(l["vote_event"], logged_version(m))]
    tonight_keys = frozenset(_dedupe_key(v) for v in scraped) - {""}
    # Tonight's substances, once: the rename rules compare each vote with the rest of tonight's.
    known = {id(l["vote_event"]): sub for l, (_, sub) in zip(new_lines, tonight)} if findings is not None else None
    to_add: list[dict[str, Any]] = []
    for line in new_lines:
        vote = line["vote_event"]
        lines = existing + to_add
        match = _find_vote(lines, vote)
        last = None
        if match is not None:
            last = next(l for l in reversed(lines) if l.get("id") == match["id"])
        if test is not None and test(vote, last["vote_event"] if last else None):
            if skipped is not None:
                skipped.append(line)
            continue
        finding = None
        if findings is not None:
            finding = vote_key_finding(lines, vote, match, tonight_keys, scraped, known)
            if finding is not None:
                finding = {**finding, "bill": line.get("bill_id")}
                findings.append(finding)
        if match is not None:
            if any(l is last for l in to_add):
                continue  # already logged tonight (a second version, or a new vote's twin)
            last_substance = vote_substance(last["vote_event"])
            if any(m is not None and m["id"] == match["id"] and s == last_substance for m, s in tonight):
                continue  # rule 1
            line["id"] = match["id"]  # a correction keeps the id of what it corrects
        else:
            _unique_id(line, taken, vote_keys(vote))
        to_add.append(line)
        if finding is not None and finding["kind"] == "likely_rename":
            finding.update(new_id=line["id"], first_seen=line.get("first_seen"))
    return to_add


# --------------------------------------------------------------------------
# The old layout
# --------------------------------------------------------------------------


def has_legacy_logs(repo_root: Union[str, Path]) -> bool:
    """Whether any bill or session in the repo still has an old-layout logs/ folder."""
    root = Path(repo_root)
    for pattern in ("country:*/state:*/sessions/*/bills/*/logs", "country:*/state:*/sessions/*/logs"):
        if any(p.is_dir() for p in root.glob(pattern)):
            return True
    return False


class ConvertStats:
    def __init__(self) -> None:
        self.bills_converted = 0
        self.files_folded = 0
        self.duplicates_dropped = 0
        self.symlinks_removed = 0
        # Files left in place because they couldn't be read or recognised. Never
        # deleted: a conversion must not lose data it doesn't understand.
        self.left_in_place: list[str] = []

    def add(self, other: "ConvertStats") -> None:
        self.bills_converted += other.bills_converted
        self.files_folded += other.files_folded
        self.duplicates_dropped += other.duplicates_dropped
        self.symlinks_removed += other.symlinks_removed
        self.left_in_place.extend(other.left_in_place)

    def as_dict(self) -> dict[str, Any]:
        return {
            "bills_converted": self.bills_converted,
            "files_folded": self.files_folded,
            "duplicates_dropped": self.duplicates_dropped,
            "symlinks_removed": self.symlinks_removed,
            "left_in_place": self.left_in_place,
        }


def _bill_metadata(bill_dir: Path) -> dict[str, Any]:
    try:
        return json.loads((bill_dir / "metadata.json").read_text(encoding="utf-8"))
    except Exception:
        return {}


def _first_logged(meta: dict[str, Any]) -> dict[tuple, str]:
    """When the pipeline first logged each action, from metadata.json's
    actions[]._processing.log_file_created, keyed like action_key()."""
    out = {}
    for a in meta.get("actions") or []:
        stamp = (a.get("_processing") or {}).get("log_file_created")
        if stamp:
            out[(a.get("date"), _squash(a.get("description")), a.get("organization_id"))] = stamp
    return out


def _current_action_shape(action: dict[str, Any], session_id: str, sources: list) -> dict[str, Any]:
    """Old log files hold the action in OpenStates' own shape (date,
    organization_id, classification); the writer has since used occurred_at,
    jurisdiction_id, classifications plus session_id/entity_type/sources. 36 of
    the 56 repos hold both (checked 2026-11-24). Converted lines all get the
    current shape, so readers and the duplicate check see one shape. The missing
    session and sources are filled in the way the writer fills them: the bill's
    session and its metadata.json sources."""
    if "occurred_at" in action or "date" not in action:
        return action
    return {
        "description": action.get("description", "no_description"),
        "occurred_at": action.get("date", "no_date"),
        "jurisdiction_id": action.get("organization_id", "no_jurisdiction"),
        "session_id": session_id,
        "entity_type": "bill",
        "classifications": action.get("classification", []),
        "related_entities": action.get("related_entities", []),
        "sources": sources,
    }


def legacy_file_to_line(
    path: Path, first_logged: dict[tuple, str], session_id: str = "", sources: Optional[list] = None
) -> Optional[tuple[str, dict[str, Any]]]:
    """An old logs/*.json file -> ("action" | "vote_event", line), or None if it
    isn't a log we recognise."""
    try:
        content = json.loads(path.read_text(encoding="utf-8"))
    except Exception:
        return None
    if not isinstance(content, dict):
        return None
    stem = path.name[: -len(".json")] if path.name.endswith(".json") else path.name

    if isinstance(content.get("action"), dict):
        action = _current_action_shape(content["action"], session_id, sources or [])
        return "action", {
            "id": stem,
            "first_seen": first_logged.get(action_key(action)),
            "chamber": chamber_of(action.get("jurisdiction_id")),
            "action": action,
            "bill_id": content.get("bill_id"),
        }
    if "vote_event" in path.name or "motion_text" in content or "votes" in content:
        return "vote_event", {
            "id": stem,
            # The old layout kept no record of when a vote was first seen; the
            # backfill from the raw scraper history fills this in.
            "first_seen": None,
            "chamber": chamber_of(content.get("organization")),
            "vote_event": content,
            "bill_id": content.get("bill_identifier"),
        }
    return None


def legacy_jsonl_to_lines(
    path: Path, first_logged: dict[tuple, str], session_id: str = "", sources: Optional[list] = None
) -> Optional[list[tuple[str, dict[str, Any]]]]:
    """An old logs/action_logs.jsonl -> [("action", line), ...], or None if any
    line isn't an action we recognise (then the whole file is left in place).

    The formatter briefly wrote this form (Taha's first JSONL step: one
    {"action", "bill_id"} object per line, inside logs/) to 118 IL bills between
    2026-09-22 and 09-25. Each line is an old action file's content without the
    file, so its id is the filename the old writer would have given it.
    """
    try:
        raw_lines = read_lines(path)
    except Exception:
        return None
    out = []
    for content in raw_lines:
        if not isinstance(content, dict) or not isinstance(content.get("action"), dict):
            return None
        action = _current_action_shape(content["action"], session_id, sources or [])
        stem = legacy_action_id({
            "date": action.get("occurred_at"),
            "description": action.get("description", "no_description"),
            "classification": action.get("classifications") or [],
            "organization_id": action.get("jurisdiction_id"),
        })
        out.append(("action", {
            "id": stem,
            "first_seen": first_logged.get(action_key(action)),
            "chamber": chamber_of(action.get("jurisdiction_id")),
            "action": action,
            "bill_id": content.get("bill_id"),
        }))
    return out


def _sort_key(line: dict[str, Any], kind: str) -> tuple:
    # The government's date, then id. Used to order one batch of new entries, and
    # converted entries (which have no record of the order they were first seen in;
    # the old filenames sorted by this date too).
    obj = line.get(kind) or {}
    date = obj.get("occurred_at") if kind == "action" else obj.get("start_date")
    stamp = format_timestamp(date) or (_TS_PREFIX.match(line.get("id") or "") or [None, None])[1]
    return (stamp is None, stamp or "", line.get("id") or "")


def _parse_time(stamp: Optional[str]) -> Optional[datetime]:
    if not stamp:
        return None
    try:
        # Python 3.9 (the action's version) doesn't read a trailing "Z".
        return datetime.fromisoformat(stamp.replace("Z", "+00:00"))
    except ValueError:
        return None


def _earlier(a: Optional[str], b: Optional[str]) -> Optional[str]:
    """The earlier of two first_seen stamps; a missing or unreadable one loses."""
    ta, tb = _parse_time(a), _parse_time(b)
    if ta is None:
        return b if tb is not None else a or b
    if tb is None or ta <= tb:
        return a
    return b


def _same_vote(a: dict[str, Any], b: dict[str, Any]) -> bool:
    id_a, fallback_a = vote_keys(a)
    id_b, fallback_b = vote_keys(b)
    return bool(id_a and id_b and id_a == id_b) or fallback_a == fallback_b


def _rename(later: list[dict[str, Any]], old_id: str, new_id: str) -> None:
    """Give every line with id `old_id` the id `new_id`, unless another entry already
    uses `new_id` (then the backfill's id stays, so ids stay unique)."""
    if old_id == new_id or any(line.get("id") == new_id for line in later):
        return
    for line in later:
        if line.get("id") == old_id:
            line["id"] = new_id


def _fold_into_later(kind: str, converted: list[dict[str, Any]], later: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Merge old-file lines with lines already in the .jsonl file, which on a
    converted repo come from backfill_logs.py (the raw scraper history) or the
    nightly formatter. Returns the old-file lines to keep; edits `later` in place.

    An old file that duplicates a later line is dropped: the later line has the
    scrape's commit time, the old file only the formatter's run time
    (_processing.log_file_created, which a reformat rewrites: 12,240 KY actions say
    July 2026) or nothing (votes). The later line keeps the earlier of the two
    first_seen values, since an entry seen before the raw history began
    (Nov 2025) is better dated by the old file, and takes the old file's id, the
    name people and tools already know.

    A vote also has versions. An old vote file equal to one of the later versions
    is a duplicate as above. One with the same identity but different substance
    from every later version is an older version from before the raw history: it
    is kept, goes first, and shares the vote's id, as the start of its history.
    """
    kept = []
    for old in converted:
        if kind == "action":
            key = action_key(old["action"])
            match = next((l for l in later if action_key(l.get("action") or {}) == key), None)
            if match is None:
                kept.append(old)
                continue
            match["first_seen"] = _earlier(old.get("first_seen"), match.get("first_seen"))
            _rename(later, match["id"], old["id"])
            continue

        vote = old["vote_event"]
        versions = [l for l in later if _same_vote(l.get("vote_event") or {}, vote)]
        if not versions:
            kept.append(old)
            continue
        _rename(later, versions[0]["id"], old["id"])
        same = next((l for l in versions if vote_substance(l["vote_event"]) == vote_substance(vote)), None)
        if same is not None:
            same["first_seen"] = _earlier(old.get("first_seen"), same.get("first_seen"))
            continue
        old["id"] = versions[0]["id"]  # after the rename: one id for the vote's whole history
        kept.append(old)
    return kept


def convert_bill(bill_dir: Union[str, Path]) -> ConvertStats:
    """Fold bills/{id}/logs/*.json into the bill's two .jsonl files, then delete them.

    Converted lines go before anything already in the .jsonl files (they are older),
    so this rewrites the files once, the only time anything but appending happens.
    Where an old file and a line already in the .jsonl file are the same entry,
    the .jsonl line wins (see _fold_into_later).
    """
    bill_dir = Path(bill_dir)
    stats = ConvertStats()
    legacy_dir = bill_dir / LEGACY_LOG_DIR
    if not legacy_dir.is_dir() or legacy_dir.is_symlink():
        return stats

    meta = _bill_metadata(bill_dir)
    first_logged = _first_logged(meta)
    # bills/{id}/ sits in sessions/{session}/bills/
    session_id = meta.get("legislative_session") or bill_dir.parent.parent.name
    sources = meta.get("sources") or []
    folded: list[Path] = []
    converted: dict[str, list[dict[str, Any]]] = {"action": [], "vote_event": []}
    for path in sorted(legacy_dir.iterdir()):
        if path.is_file() and path.name == ACTION_LOG_FILE:
            parsed_many = legacy_jsonl_to_lines(path, first_logged, session_id, sources)
        elif path.is_file() and path.suffix == ".json":
            one = legacy_file_to_line(path, first_logged, session_id, sources)
            parsed_many = [one] if one else None
        else:
            parsed_many = None
        if parsed_many is None:
            stats.left_in_place.append(str(path))
            continue
        for kind, line in parsed_many:
            converted[kind].append(line)
        folded.append(path)

    for kind, filename, append_at in (
        ("action", ACTION_LOG_FILE, _append_actions_at),
        ("vote_event", VOTE_EVENT_LOG_FILE, _append_votes_each),
    ):
        lines = converted[kind]
        if not lines:
            continue
        path = bill_dir / filename
        later = read_lines(path)
        kept = _fold_into_later(kind, lines, later)
        # Write the old-file lines that remain first, then re-add anything already
        # in the new file through the normal duplicate checks.
        tmp = path.with_name(filename + ".tmp")
        if tmp.exists():
            tmp.unlink()
        added = append_at(tmp, kept)
        if kind == "action":
            # _fold_into_later already dropped the old files these lines duplicate,
            # so they go in as they are. Not through the duplicate checks: a
            # rewording repeats its action's id on purpose. Only an id an old file
            # now uses moves aside (the whole group, so its rewordings follow).
            old_ids = {l.get("id") for l in read_lines(tmp)}
            moved: dict[str, str] = {}
            for l in later:
                if l.get("id") in old_ids:
                    moved.setdefault(l["id"], f"{l['id']}~{_short_hash(action_key(l['action']))}")
                    l["id"] = moved[l["id"]]
            _append(tmp, later, "action", keep_order=True)
            added += len(later)
        else:
            # Lines already in the new-layout file keep their first-seen order.
            added += append_at(tmp, later, keep_order=True)
        stats.duplicates_dropped += len(lines) + len(later) - added
        tmp.replace(path)

    # Delete only after the new files are in place: a crash in between leaves both
    # copies, and the next conversion folds them again without duplicating.
    for path in folded:
        path.unlink()
    if folded:
        stats.files_folded = len(folded)
        stats.bills_converted = 1
    try:
        legacy_dir.rmdir()  # only succeeds when empty
    except OSError:
        pass
    return stats


def remove_session_log_symlinks(session_dir: Path) -> ConvertStats:
    """Delete sessions/{s}/logs/, which only ever held symlinks into bills/.
    Only symlinks are removed; a real file there is reported and kept."""
    stats = ConvertStats()
    logs_dir = session_dir / LEGACY_LOG_DIR
    if not logs_dir.is_dir() or logs_dir.is_symlink():
        return stats
    for path in sorted(logs_dir.iterdir()):
        if path.is_symlink():
            path.unlink()
            stats.symlinks_removed += 1
        else:
            stats.left_in_place.append(str(path))
    try:
        logs_dir.rmdir()
    except OSError:
        pass
    return stats


def convert_repo(repo_root: Union[str, Path]) -> ConvertStats:
    """Convert every bill under country:*/state:*/sessions/* to the .jsonl layout.
    Idempotent: on a converted repo it finds nothing and changes nothing."""
    stats = ConvertStats()
    for session_dir in sorted(Path(repo_root).glob("country:*/state:*/sessions/*")):
        if not session_dir.is_dir():
            continue
        stats.add(remove_session_log_symlinks(session_dir))
        bills_dir = session_dir / "bills"
        if bills_dir.is_dir():
            for bill_dir in sorted(bills_dir.iterdir()):
                if bill_dir.is_dir():
                    stats.add(convert_bill(bill_dir))
    return stats
