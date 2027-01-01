"""
Guards for the nightly bill update.

Every bill in a scrape is processed every night, and its metadata.json is
rewritten from tonight's scrape. Scrapers sometimes fail on part of a page and
return a bill with a field empty that was filled the night before. Two guards:

(a) keep_nonempty: never replace a non-empty field with an empty one. Last
    night's value stays until the field comes back, and every night it's kept is
    listed in .windycivi/errors/kept_empty_fields.json (bill, field, the scrape it
    was first kept on). Only the first night is recorded, so the file changes only
    when a field is first kept or comes back, not every night it stays missing;
    the printed "Kept last night's ..." line shows it's ongoing.
(c) finish: a field that vanished from most of a state's bills in one night is
    a scraper regression, not news. It prints a GitHub ::warning:: and writes
    .windycivi/errors/field_regressions.json (a JSON list, one entry per field:
    state, night, field, bills_lost, bills_had) for the daily audit in
    actions/openstates-scrape-audits/ to read. The file is removed on a night
    nothing fires. The run goes on: guard (a) has already kept the data.

(d) vote keys: signs that a state's vote dedupe_key stopped meaning one roll call
    (log_jsonl.vote_key_finding: keys renamed on the same website, or a key that now
    names another vote) print a ::warning:: and go to
    .windycivi/errors/vote_key_changes.json, kept 7 days so the daily audit
    (daily-scraper-error-digest.py) sees them whenever it runs. At most 50 per kind
    per night, plus one {"kind", "more": n} entry for the rest (a state-wide rename
    would otherwise commit thousands). Readers count votes
    by dedupe_key, so either one miscounts until the rule learns the new keys.
    A "likely_rename" (NJ's dated keys, PR's "-000N": log_jsonl._likely_rename) has
    its own kind there, with one {"kind", "more", "by_rule"} entry per night (the
    night's count per rule),
    and every one also goes to .windycivi/vote_key_renames.jsonl (RENAMES_FILE):
    one line per pair, deduped by (path, old_key, new_key), never capped and never
    removed, for the one-time relabel (a pair is pending until the relabel lists it
    in .windycivi/relabels/). An "ambiguous" pair (two or more new keys could be the
    old vote) has a line per candidate, all in "new_keys"; a person decides those.
    `night` is always a UTC stamp. The log itself is written as before; one
    ::warning:: line per night gives the count (main's per-kind line leaves it out).

Guard (b), whitespace-only description changes, is in merge_actions
(processing_tracker.py), which matches actions the way the action log does.
"""

from __future__ import annotations

import json
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Optional

# The fields guard (a) protects. Scrapers lose a field on every bill at once and
# often never get it back: IL's scrape has had no abstracts since 2026-07-13
# (8,648 bills) and KY's no sponsors since 2026-08-20 (1,707 bills); NH lost
# sponsors on 1,143 bills on 2025-12-25 and 12-30, and versions on 1,126 on
# 2026-08-21, then recovered (measured on the raw history, see
# tamara-notes/processes/workstreams/shared-docs/bill-skip-option-c.md). Without
# the guard every IL abstract and KY sponsor would leave metadata.json the first
# night, and with them the dashboards and govbot load. `title` too, but only an
# empty one: a changed title is a real change (GA HR13's title fix).
GUARDED_FIELDS = (
    "title",
    "sponsorships",
    "actions",
    "versions",
    "documents",
    "abstracts",
    "other_titles",
    "subject",
    "sources",
)

# Guard (c) fires for a field when more than this share of the bills that had it
# last night have it empty tonight, among at least this many bills (so a field
# few bills have doesn't fire on a handful of real removals). Measured over every
# raw scrape of KY, GA, WY, MT, TN, IL, CA and NH (25 Nov 2026): among night/field
# losses on 20+ bills, every real scraper failure lost 69-100% of the field and
# everything else under 20%, nothing in between.
FIELD_REGRESSION_THRESHOLD = (0.5, 20)  # (share of the bills that had it, minimum bills)

KEPT_FILE = "kept_empty_fields.json"
REGRESSION_FILE = "field_regressions.json"
VOTE_KEY_FILE = "vote_key_changes.json"
VOTE_KEY_NIGHTS = 7  # how long a vote key finding stays in the file
VOTE_KEY_CAP = 50  # findings kept per kind per night; the rest are counted in one "more" entry
RENAMES_FILE = "vote_key_renames.jsonl"  # in .windycivi/, beside errors/: kept until the relabel, not an error
RENAME_FIELDS = ("path", "bill", "session", "old_key", "new_key", "new_keys", "rule", "vote", "night", "old_ids", "new_id")


def is_empty(value: Any) -> bool:
    if value is None:
        return True
    if isinstance(value, str):
        return not value.strip()
    if isinstance(value, (list, dict)):
        return not value
    return False


def _write_or_remove(path: Path, content: Any) -> None:
    """Write `content` (sorted, so the same night gives the same bytes), or remove
    the file when there's nothing to report."""
    if not content:
        if path.exists():
            path.unlink()
        return
    text = json.dumps(content, indent=2, sort_keys=True) + "\n"
    if not path.exists() or path.read_text(encoding="utf-8") != text:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")


def _utc(*whens: Any) -> str:
    """The first of `whens` that reads as a time, as `YYYY-MM-DDTHH:MM:SSZ` (a time without an offset is taken as
    UTC); the time now if none does. The renames file's `night` must always be a valid UTC stamp: the auditor
    refuses the whole file otherwise."""
    for when in whens:
        try:
            t = datetime.fromisoformat(str(when).replace("Z", "+00:00"))
        except (TypeError, ValueError):
            continue
        return (t if t.tzinfo else t.replace(tzinfo=timezone.utc)).astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


class BillGuards:
    """One run's guards. Make one per run, pass it to every handle_bill call,
    then call finish()."""

    def __init__(self, errors_folder: Path, state: str, first_seen: Optional[str]) -> None:
        self.state = state
        self.kept_path = Path(errors_folder) / KEPT_FILE
        self.regression_path = Path(errors_folder) / REGRESSION_FILE
        self.vote_key_path = Path(errors_folder) / VOTE_KEY_FILE
        self.renames_path = Path(errors_folder).parent / RENAMES_FILE
        self.vote_keys: list[dict[str, Any]] = []  # filled by append_votes
        # The scrape's commit time names the night, so a re-run of the same
        # scrape writes the same files.
        self.night = first_seen
        # The run's own time: the renames file's `night` when neither the finding nor the run has a first_seen.
        self.started = datetime.now(timezone.utc).isoformat(timespec="seconds")
        try:
            self.kept: dict[str, dict] = json.loads(self.kept_path.read_text(encoding="utf-8"))
        except (FileNotFoundError, ValueError):
            self.kept = {}
        self.had: Counter = Counter()
        self.lost: Counter = Counter()  # also the bills kept tonight, per field
        # Not a guard: each bill's substance-field digests and content_latest_update as they were before tonight's
        # run, set when the bill is first handled tonight (handlers/bill.py), so a second copy of the bill in the
        # same scrape is compared with the same baseline
        self.content_before: dict[str, tuple] = {}
        # Not a guard either: {bill folder: action keys of all its files in tonight's scrape}, for the bills with
        # more than one file (handlers/bill.py scrape_action_keys), so a copy's wording isn't taken as gone from the
        # scrape while another copy has it (log_jsonl.select_new_actions)
        self.scrape_actions: dict[str, set] = {}

    def keep_nonempty(self, bill_key: str, previous: dict[str, Any], data: dict[str, Any]) -> list[str]:
        """Guard (a), in place on `data` (tonight's bill). Returns the fields kept
        from `previous` (the bill's metadata.json). Also counts, per field, the
        bills that had it and the ones that lost it tonight, for guard (c)."""
        kept = []
        for field in GUARDED_FIELDS:
            if is_empty(previous.get(field)):
                continue
            self.had[field] += 1
            if is_empty(data.get(field)):
                self.lost[field] += 1
                data[field] = previous[field]
                kept.append(field)

        before = self.kept.get(bill_key, {})
        entry = {field: {"first_kept": (before.get(field) or {}).get("first_kept", self.night)} for field in kept}
        if entry:
            self.kept[bill_key] = entry
        else:
            self.kept.pop(bill_key, None)  # every field came back (or never left)
        return kept

    def regressions(self) -> list[dict[str, Any]]:
        """Guard (c): one entry per field over the threshold."""
        share, min_bills = FIELD_REGRESSION_THRESHOLD
        return [
            {
                "state": self.state,
                "night": self.night,
                "field": field,
                "bills_lost": self.lost[field],
                "bills_had": self.had[field],
            }
            for field in GUARDED_FIELDS
            if self.had[field] >= min_bills and self.lost[field] > share * self.had[field]
        ]

    def finish(self) -> dict[str, Any]:
        """Write the two files and print the night's warnings. Returns
        {"kept": {field: bills kept tonight}, "regressions": [...]}."""
        _write_or_remove(self.kept_path, self.kept)
        for field, n in sorted(self.lost.items()):
            print(
                f"⚠️ Kept last night's {field} on {n} bills: tonight's scrape had it empty "
                f"(see .windycivi/errors/{KEPT_FILE})"
            )

        found = self.regressions()
        for r in found:
            print(
                f"::warning::Scraper regression? {r['field']} is empty tonight on {r['bills_lost']} of the "
                f"{r['bills_had']} {r['state'].upper()} bills that had it. Last night's values were kept."
            )
        _write_or_remove(self.regression_path, found)

        # likely_rename has its own line below.
        for kind, n in sorted(Counter(f["kind"] for f in self.vote_keys if f["kind"] != "likely_rename").items()):
            print(
                f"::warning::Vote keys: {n} {self.state.upper()} vote(s) tonight show {kind} "
                f"(see .windycivi/errors/{VOTE_KEY_FILE}). Votes may be counted twice or merged."
            )
        likely = [f for f in self.vote_keys if f.get("kind") == "likely_rename"]
        added = self._record_renames(likely)
        if likely:
            # One line per repo per night, not one per vote: a rename is one event for the whole state. "At
            # least": the two rules don't catch every rename (NC's form change with a clock fix, PR's renames
            # that also changed motion_classification).
            # Count votes, not lines: an ambiguous vote has a line per candidate key.
            groups = {(f.get("path"), f.get("old_key")) for f in likely if f.get("vote") == "ambiguous"}
            unsure = sum(1 for f in likely if f.get("vote") == "ambiguous")
            votes = len(likely) - unsure + len(groups)
            print(f"::warning::At least {votes} likely renamed vote(s) in {self.state.upper()} tonight "
                  f"({added} new line(s) in .windycivi/{RENAMES_FILE}); the one-time relabel "
                  f"(actions/format/relabel_vote_keys.py, one commit per repo on an OK) fixes them. Until then readers "
                  f"read each of those votes twice."
                  + (f" {len(groups)} of them are ambiguous ({unsure} candidate keys: two or more new keys could be "
                     f"the one old vote); a person decides those." if groups else ""))
        _write_or_remove(self.vote_key_path, self._vote_key_entries())
        return {"kept": dict(self.lost), "regressions": found, "vote_keys": list(self.vote_keys)}

    def _record_renames(self, likely: list[dict[str, Any]]) -> int:
        """Append tonight's likely renames not already in RENAMES_FILE; returns how many. The file is only
        appended to, so a night with none new leaves it as it was (a re-run, or a re-format of an older scrape,
        adds nothing).
        A line that doesn't read (blank, torn, not an object) is skipped with a ::warning::, never fatal: the
        night's data still gets committed, and the line stays for a person to fix. An append after a file that
        doesn't end in a newline starts on a fresh line, as log_jsonl._append does."""
        known = set()
        try:
            text = self.renames_path.read_text(encoding="utf-8")
        except FileNotFoundError:
            text = ""
        bad = 0
        # Split on "\n" only, as log_jsonl.read_lines: str.splitlines() also splits on U+2028, U+0085 and others,
        # which json.dumps(ensure_ascii=False) writes raw inside a key.
        rows = text.split("\n")
        if rows and rows[-1] == "":
            rows.pop()  # after the final newline
        for n, raw in enumerate(rows, 1):
            try:
                e = json.loads(raw)
            except ValueError:
                e = None
            if not isinstance(e, dict):
                bad += 1
                if bad <= 5:
                    print(f"::warning::{RENAMES_FILE} line {n} doesn't read as a pair ({raw[:60]!r}); skipped, please fix it")
                continue
            known.add((e.get("path"), e.get("old_key"), e.get("new_key")))
        if bad > 5:
            print(f"::warning::{RENAMES_FILE}: {bad} lines don't read as pairs in all")
        new = []
        for f in likely:
            entry = {**{k: f.get(k) for k in RENAME_FIELDS}, "state": self.state}
            path = str(entry["path"] or "")
            entry["session"] = path.split("/sessions/", 1)[1].split("/", 1)[0] if "/sessions/" in path else None
            entry["night"] = _utc(f.get("first_seen"), self.night, self.started)
            ident = (entry["path"], entry["old_key"], entry["new_key"])
            if ident not in known:
                known.add(ident)
                new.append(entry)
        if new:
            self.renames_path.parent.mkdir(parents=True, exist_ok=True)
            with open(self.renames_path, "a", encoding="utf-8") as out:
                if text and not text.endswith("\n"):
                    out.write("\n")
                out.writelines(json.dumps(e, ensure_ascii=False, sort_keys=True) + "\n" for e in new)
        return len(new)

    def _vote_key_entries(self) -> list[dict[str, Any]]:
        """This run's vote key findings plus every other run's from the last
        VOTE_KEY_NIGHTS days. A re-run of the same scrape (the same `night`) replaces its own;
        another run the same day, or a re-format of an older scrape, keeps the rest."""
        night = self.night or datetime.now(timezone.utc).isoformat()
        oldest = (datetime.now(timezone.utc).date() - timedelta(days=VOTE_KEY_NIGHTS)).isoformat()
        try:
            earlier = json.loads(self.vote_key_path.read_text(encoding="utf-8"))
        except (FileNotFoundError, ValueError):
            earlier = []
        kept = [e for e in earlier if isinstance(e, dict) and e.get("night") != night and str(e.get("night", ""))[:10] > oldest]
        new: list[dict[str, Any]] = []
        for kind, n in sorted(Counter(f["kind"] for f in self.vote_keys).items()):
            found = [f for f in self.vote_keys if f["kind"] == kind]
            new += [{**f, "state": self.state, "night": night} for f in found[:VOTE_KEY_CAP]]
            if kind == "likely_rename":
                # Always one summary entry: "more" (the ones beyond the cap, as for every kind, so the digest's
                # count stays right) and the night's total per rule.
                new.append({"kind": kind, "more": max(0, n - VOTE_KEY_CAP), "by_rule": dict(sorted(Counter(
                    str(f.get("rule")) for f in found).items())), "state": self.state, "night": night})
            elif n > VOTE_KEY_CAP:
                new.append({"kind": kind, "more": n - VOTE_KEY_CAP, "state": self.state, "night": night})
        return sorted(kept + new, key=lambda e: json.dumps(e, sort_keys=True))
