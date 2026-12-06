"""
Per-bill JSON Lines logs: bills/{bill_id}/action_logs.jsonl and vote_event_logs.jsonl.

Purpose: every night's scrape is the whole dataset, so these files mark what is
NEW. They are append-only. A night's new actions and votes are added to the end
of each bill's files, in the order we first saw them, and existing lines are
never edited, reordered or removed. So `git diff` of a night's commit lists
exactly the bills with new activity, and the added lines are exactly the new
entries.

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
  history gets the right date. null when unknown (converted entries we have no
  record for).
- `chamber` is the plain value from the "~{"classification": "lower"}" string
  beside it, for readers that can't decode that.

Duplicates: an action is the same action when its date, description (ignoring
whitespace, since some scrapers start emitting line breaks inside descriptions)
and chamber match. A vote is the same vote when its roll-call identifier, date and
motion match (scrapers reuse identifiers across votes; see vote_keys),
or, failing that, its date, motion, chamber and counts match, unless the scrape
itself tells two such votes apart by a different identifier, or by source URLs of
the same shape that differ (separate roll calls; see _told_apart). A vote seen again
with different substance (result, counts, member votes, motion) is a correction:
it is appended as a new line with the same id, and readers take the last line
for each id.
"""

from __future__ import annotations

import hashlib
import json
import re
from datetime import datetime
from urllib.parse import parse_qsl, urlencode, urlsplit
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

    The identifier key is the roll-call identifier plus the date and motion,
    because scrapers reuse one identifier across different votes: VA puts the
    bill's document number ("26200060D") on every procedural entry ("Presented",
    "Laid on Clerk's Desk", same day), and MT gives a committee vote and the later
    floor vote the same id ("2025-SB 80-562"). With the identifier alone those
    were read as one vote, re-logged as a "correction" every night (51,535 VA
    lines in the backfill). Within one identifier, date and motion, a change in
    counts or member votes is still a correction.

    The fallback includes the counts because date + motion + chamber alone is not
    unique: PA HB 1549 had two committee roll calls on one tabling motion at the
    same time (roll calls 649 and 650).
    """
    identifier = (vote.get("identifier") or "").strip()
    motion = _squash(vote.get("motion_text"))
    id_key = (identifier, vote.get("start_date"), motion) if identifier else None
    counts = sorted((c.get("option"), c.get("value")) for c in vote.get("counts") or [])
    fallback = (vote.get("start_date"), motion, vote.get("organization"), tuple(counts))
    return id_key, fallback


def _norm_url(url: str) -> str:
    """A source URL with the differences that don't change the page removed:
    http/https, upper case and "www." in the host, a trailing slash, the order of
    the query parameters."""
    try:
        parts = urlsplit(url.strip())
    except ValueError:
        return url.strip()
    scheme = "https" if parts.scheme.lower() in ("http", "https") else parts.scheme.lower()
    host = parts.netloc.lower()
    host = host[4:] if host.startswith("www.") else host
    query = urlencode(sorted(parse_qsl(parts.query, keep_blank_values=True)))
    return f"{scheme}://{host}{parts.path.rstrip('/')}" + (f"?{query}" if query else "") + (
        f"#{parts.fragment}" if parts.fragment else "")


def _source_urls(vote: dict[str, Any]) -> frozenset:
    return frozenset(_norm_url(s["url"]) for s in vote.get("sources") or [] if s.get("url"))


def _url_shape(url: str) -> str:
    """A normalized URL with its numbers masked: two URLs of one shape point at
    pages of one kind (azleg.gov's ...billStatusActionId=#...), so different
    numbers there mean different pages."""
    return re.sub(r"\d+", "#", url)


def _identifier(vote: dict[str, Any]) -> Optional[tuple]:
    """The roll-call identifier, by its numbers when it has any, so "02184" and
    "RC 2184" are one identifier."""
    raw = (vote.get("identifier") or "").strip()
    if not raw:
        return None
    numbers = tuple(int(n) for n in re.findall(r"\d+", raw))
    return numbers or (re.sub(r"[^0-9a-z]", "", raw.lower()),)


def _numbers(vote: dict[str, Any]) -> frozenset:
    """Every number in a vote's identifier and source URLs: a roll call's number
    usually survives a change of URL format (azleg.gov's 236233 is in both)."""
    text = " ".join(sorted(_source_urls(vote))) + " " + (vote.get("identifier") or "")
    return frozenset(int(n) for n in re.findall(r"\d+", text))


def _told_apart(a: dict[str, Any], b: dict[str, Any]) -> bool:
    """Whether the scraper itself says two votes are separate roll calls.

    - Both have a roll-call identifier: apart when the identifiers differ (by
      their numbers: "02184" and "2184" are one).
    - Otherwise both need source URLs, and they are apart only when they share
      no URL and two of their URLs have the same shape (_url_shape) but differ.
      So a URL that changes format (lso.wyoleg.gov -> wyoleg.gov, or azleg.gov's
      API address -> its page address) never splits a vote, and neither does a
      source added to one copy (a journal PDF next to the roll-call page).

    Needed because vote_keys' fallback can't tell apart two roll calls with the
    same day, motion, chamber and counts: AZ SB 1739 had three "failed to pass"
    Senate votes on 2025-06-19, 6-23 each, each on its own azleg.gov page
    (billStatusActionId 236232, 236233, 236234), and the second and third were
    dropped as copies of the first."""
    ia, ib = _identifier(a), _identifier(b)
    if ia and ib:
        return ia != ib
    sa, sb = _source_urls(a), _source_urls(b)
    if not sa or not sb or sa & sb:
        return False
    shapes = {_url_shape(u) for u in sa}
    return any(_url_shape(u) in shapes for u in sb)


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
    """Give `line` an id no other entry in its file has (in place)."""
    if line["id"] in taken:
        base, n = line["id"], 0
        line["id"] = f"{base}~{_short_hash(identity)}"
        while line["id"] in taken:  # separate votes with the same identity (see _told_apart)
            n += 1
            line["id"] = f"{base}~{_short_hash([identity, n])}"
    taken.add(line["id"])


def append_actions(
    bill_dir: Union[str, Path],
    new_lines: Iterable[dict[str, Any]],
    rewordings: Optional["Rewordings"] = None,
    added: Optional[list[dict[str, Any]]] = None,
) -> int:
    """Append the actions not already in the bill's action_logs.jsonl. Returns how
    many, and puts the appended lines in `added` when given. Pass
    find_rewordings(previous scrape's actions, tonight's) so a reworded action is
    logged as a correction of the one it rewords (see find_rewordings)."""
    return _append_actions_at(Path(bill_dir) / ACTION_LOG_FILE, new_lines, rewordings=rewordings, added=added)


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


def select_new_actions(
    seen: set,
    taken: set,
    new_lines: Iterable[dict[str, Any]],
    rewordings: Optional[Rewordings] = None,
    id_of: Optional[dict[tuple, str]] = None,
) -> list[dict[str, Any]]:
    """The lines of `new_lines` whose action isn't in `seen` (action_key()s already
    in the file), with ids made unique against `taken`. Updates both sets. The
    nightly writer and backfill_logs.py both decide "is this new?" here.

    A line that `rewordings` pairs with an action already in the file is a
    correction: it takes that action's id (`id_of`: action_key -> id of the
    file's lines, updated here), and readers show the last line per id."""
    to_add = []
    pairs = rewordings.pairs if rewordings else {}
    for line in new_lines:
        key = action_key(line["action"])
        if key in seen:
            continue
        seen.add(key)
        old_id = id_of.get(pairs[key]) if id_of is not None and key in pairs else None
        if old_id is not None:
            line["id"] = old_id  # a rewording keeps the id of the action it rewords
        else:
            _unique_id(line, taken, key)
        if id_of is not None:
            id_of[key] = line["id"]
        to_add.append(line)
    return to_add


def _append_actions_at(
    path: Path,
    new_lines: Iterable[dict[str, Any]],
    keep_order: bool = False,
    rewordings: Optional["Rewordings"] = None,
    added: Optional[list[dict[str, Any]]] = None,
) -> int:
    existing = read_lines(path)
    seen = {action_key(line.get("action") or {}) for line in existing}
    taken = {line.get("id") for line in existing}
    id_of = {action_key(line.get("action") or {}): line.get("id") for line in existing}
    to_add = select_new_actions(seen, taken, new_lines, rewordings, id_of)
    _append(path, to_add, "action", keep_order)
    if added is not None:
        added.extend(to_add)
    return len(to_add)


def _keys_match(a: tuple, b: tuple) -> bool:
    """_same_vote on precomputed vote_keys."""
    (id_a, fallback_a), (id_b, fallback_b) = a, b
    return bool(id_a and id_b and id_a == id_b) or fallback_a == fallback_b


def _group_tonight(votes: list[dict[str, Any]]) -> list[int]:
    """Which of one scrape's votes are versions of one vote: a group number per
    vote. Votes are one vote when vote_keys match, unless the scrape tells them
    apart (_told_apart): then they are separate roll calls that happen to share
    a day, motion, chamber and counts. A vote that could join several groups
    joins the one sharing most numbers with it (_numbers), so the same roll call
    in two URL formats in one batch ends up in one group."""
    keys = [vote_keys(v) for v in votes]
    numbers = [_numbers(v) for v in votes]
    groups: list[list[int]] = []
    group_of: list[int] = []
    for j, vote in enumerate(votes):
        best, best_overlap = None, -1
        for g, members in enumerate(groups):
            if any(_keys_match(keys[i], keys[j]) for i in members) and not any(
                    _told_apart(votes[i], vote) for i in members):
                overlap = max(len(numbers[i] & numbers[j]) for i in members)
                if overlap > best_overlap:
                    best, best_overlap = g, overlap
        if best is None:
            group_of.append(len(groups))
            groups.append([j])
        else:
            groups[best].append(j)
            group_of.append(best)
    return group_of


def _match_groups(
    existing: list[dict[str, Any]], votes: list[dict[str, Any]], group_of: list[int]
) -> tuple[dict[int, Optional[dict[str, Any]]], set]:
    """For each group of tonight's votes, the logged line of the same vote, or
    None for a new vote; and the groups whose match is a guess. Two groups never
    get the same logged vote.

    Each (group, logged vote) pair whose vote_keys match is scored, best first:
    1. the scrape doesn't tell them apart (_told_apart);
    2. they share a source URL or a roll-call identifier;
    3. how many numbers they share (_numbers): a roll call's number usually
       survives a change of URL format;
    4. the group holds the logged vote's current version (same substance);
    then the most recently logged vote. Pairs are taken best first.

    A pair taken on its first score alone, while the same group or the same
    logged vote has another untaken pair scored as well, is a guess: several roll calls changed URL
    format at once and nothing says which is which. Such a group is matched (so
    it is not logged as a new vote) but must not log a correction, which could
    land on another roll call's id."""
    keys = [vote_keys(v) for v in votes]
    numbers = [_numbers(v) for v in votes]
    substances = [vote_substance(v) for v in votes]
    members: dict[int, list[int]] = {}
    for j, g in enumerate(group_of):
        members.setdefault(g, []).append(j)
    # Each logged vote once: its most recent line (that line's substance is the
    # vote's current version), and the most recent line whose keys we compare.
    last_line: dict[Any, dict[str, Any]] = {}
    logged: list[tuple[dict[str, Any], tuple, frozenset]] = []
    for line in reversed(existing):
        last_line.setdefault(line.get("id"), line)
    seen_ids: set = set()
    pairs = []
    for g, js in members.items():
        seen_ids.clear()
        for rank, line in enumerate(reversed(existing)):
            lid = line.get("id")
            if lid in seen_ids:
                continue
            ev = line.get("vote_event") or {}
            key = vote_keys(ev)
            if not any(_keys_match(keys[j], key) for j in js):
                continue
            seen_ids.add(lid)
            consistent = any(not _told_apart(votes[j], ev) for j in js)
            ident = _identifier(ev)
            urls = _source_urls(ev)
            shared = any((ident and _identifier(votes[j]) == ident) or (urls & _source_urls(votes[j])) for j in js)
            overlap = max(len(numbers[j] & _numbers(ev)) for j in js)
            current = vote_substance((last_line[lid].get("vote_event") or {}))
            same = any(substances[j] == current for j in js)
            pairs.append(((consistent, shared, overlap, same), rank, g, line))
    pairs.sort(key=lambda p: (tuple(-int(x) for x in p[0]), p[1], p[2]))
    match: dict[int, Optional[dict[str, Any]]] = {g: None for g in members}
    guessed: set = set()
    taken: set = set()
    sure_groups: set = set()  # matched, and not by a guess
    sure_lines: set = set()
    for score, _rank, g, line in pairs:
        lid = line.get("id")
        if match[g] is not None or lid in taken:
            continue
        consistent, shared, overlap, same = score
        if not (shared or overlap or same):
            # A rival only drops out when it was matched for sure: being the last
            # one left after guesses is still a guess.
            rivals = [p for p in pairs if p[0] == score and (p[2] == g) != (p[3].get("id") == lid)
                      and p[2] not in sure_groups and p[3].get("id") not in sure_lines]
            if rivals:
                guessed.add(g)
        match[g] = line
        taken.add(lid)
        if g not in guessed:
            sure_groups.add(g)
            sure_lines.add(lid)
    return match, guessed


def append_votes(bill_dir: Union[str, Path], new_lines: Iterable[dict[str, Any]], state: Optional[str] = None) -> int:
    """Append new votes and corrections to the bill's vote_event_logs.jsonl.

    `new_lines` is every vote tonight's scrape holds for the bill, in one call
    (see select_new_votes for why). A vote whose last line matches tonight's
    scrape is skipped; one that changed is appended again under the same id (a
    correction). Returns how many lines were added.
    """
    return _append_votes_at(Path(bill_dir) / VOTE_EVENT_LOG_FILE, new_lines, state=state)


def _append_votes_at(
    path: Path, new_lines: Iterable[dict[str, Any]], keep_order: bool = False, state: Optional[str] = None
) -> int:
    existing = read_lines(path)
    taken = {line.get("id") for line in existing}
    to_add = select_new_votes(existing, taken, new_lines, state)
    _append(path, to_add, "vote_event", keep_order)
    return len(to_add)


def _append_votes_each(path: Path, lines: Iterable[dict[str, Any]], keep_order: bool = False) -> int:
    """For convert_bill: lines from logs already written (old files, then the
    backfill's), each its own night, so every version they hold is kept, in order.

    One line per call, so select_new_votes never sees two votes of one scrape
    together: separate roll calls with the same day, motion, chamber and counts
    (_told_apart) are still read as one vote here. Not a nightly path: the
    nightly writer and backfill_logs.py send each scrape's votes in one call."""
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
    to `skipped` when given."""
    new_lines = list(new_lines)
    test = SCRAPER_FAILURES.get(state or "")
    votes = [l["vote_event"] for l in new_lines]
    # Which of tonight's versions are one vote, which logged vote each is, and
    # tonight's substances.
    group_of = _group_tonight(votes)
    match_of, guessed = _match_groups(existing, votes, group_of)
    tonight = [(match_of[g], vote_substance(v)) for g, v in zip(group_of, votes)]
    # A new vote's id, given out in a fixed order (identifier, then source URLs),
    # so the same twins get the same ids whatever order the scrape lists them in.
    new_id: dict[int, str] = {}
    reserve = set(taken)
    firsts = {g: j for j, g in reversed(list(enumerate(group_of)))}
    for g in sorted((g for g in firsts if match_of[g] is None),
                    key=lambda g: (str(_identifier(votes[firsts[g]]) or ""), sorted(_source_urls(votes[firsts[g]])), firsts[g])):
        probe = {"id": new_lines[firsts[g]]["id"]}
        _unique_id(probe, reserve, vote_keys(votes[firsts[g]]))
        new_id[g] = probe["id"]
    to_add: list[dict[str, Any]] = []
    added_id: dict[int, str] = {}  # group -> id of the line logged for it tonight
    for line, g in zip(new_lines, group_of):
        vote = line["vote_event"]
        match = match_of[g]
        ref = added_id.get(g) or (match["id"] if match is not None else None)
        last = None
        if ref is not None:
            last = next(l for l in reversed(existing + to_add) if l.get("id") == ref)
        if test is not None and test(vote, last["vote_event"] if last else None):
            if skipped is not None:
                skipped.append(line)
            continue
        if g in added_id:
            continue  # already logged tonight (a second version of the vote)
        if match is not None:
            if g in guessed:
                continue  # which logged vote this is, is a guess: log no correction
            last_substance = vote_substance(last["vote_event"])
            if any(m is not None and m["id"] == match["id"] and s == last_substance for m, s in tonight):
                continue  # rule 1
            line["id"] = match["id"]  # a correction keeps the id of what it corrects
        else:
            line["id"] = new_id[g]
            taken.add(line["id"])
        to_add.append(line)
        added_id[g] = line["id"]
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
        raw_lines = [json.loads(l) for l in path.read_text(encoding="utf-8").splitlines() if l.strip()]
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
