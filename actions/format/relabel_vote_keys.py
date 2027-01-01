#!/usr/bin/env python3
"""
One-time relabel of renamed vote keys in a formatted data repo.

    python3 relabel_vote_keys.py <data repo> [--scrape <folder> | --seed-from <scraper clone> [--night <first_seen>]...]
                                 [--show-extra] [--rules <opt-in rules>] [--keep <pairs.jsonl>] [--decide <decisions.jsonl>] [--relabel-again]
                                 [--report <file.json>] [--apply [--auditor-ready]]

No --apply on any repo until #689 (the auditor's declined handling), #690 (the conflict guard), the
returned-old-key follow-up to #684, and the auditor's returns reader have all merged. The tool holds to it:
every --apply refuses, and writes nothing, unless --auditor-ready says they have.

When a scraper renames its vote keys within one form (NJ added the vote's day, 2026-12; PR added "-000N",
2026-12-29), the nightly writer logs each vote again under the new key, as main always has, and notes a likely
rename (utils/log_jsonl.py, _likely_rename). Readers then read each of those votes twice. This script fixes a
repo's log once, in one new commit:

- every line under the old key K gets the new key N as its `vote_event.dedupe_key`, and nothing else changes;
- every line under N gets the old vote's id I (picked by key, not id: another vote can share N's "~hash" id);
- lines stay in file order, so the vote's newest scrape is still its current version.

Readers then read one vote, and later nights' scrapes, which send N, match their own lines by the writer's normal
rule. Appending can't do this: two different keys of one form are two votes to every reader, even under one id.
The re-id moves N's lines from their own id to I, so a consumer keyed on N's id sees it change, once. If K comes
back in a later scrape after the relabel, the nightly logs it as a new vote; no rule here flags that, so the
returned-old-key follow-up to #684 does.

The manifest, `.windycivi/relabels/<UTC date>-vote-keys-<first 7 of the commit before>.jsonl` (the state auditor
reads only that name pattern, MANIFEST_NAME), has one line per pair: path, old_key, new_key and "action", with
"reason" (a code) and "note" (words) where they apply, the commit before, and the scrape it was checked against
(scrape_head, last_processed_sha). Git keeps every old byte.
- "relabelled": the pair was relabelled (with the id, the lines changed and re-id'd);
- "kept": a person said it is not a rename (--keep), so the new key stays its own roll call; reason
  "person_separate" unless the person gives another code;
- "declined": the tool couldn't decide, so a person does; reason is the code of REASONS.
Only "relabelled" and "kept" settle a pair. A declined pair stays pending, so a later run can settle it; a
decline is written again only when its reason differs from the pair's latest one. An ambiguous candidate is
decided when every other candidate of its group (the finding's new_keys) is kept, in this run or an earlier
manifest: it is checked like any pair and relabelled if it passes, with a note that a person kept the others.
Every --apply (a plain one, or with --decide) refuses while the log alone finds a likely rename that neither the
renames file nor this run's seed notes, on a night no seed replayed: an apply marks nights relabelled, and a
relabelled night is never seeded, so that night's pairs would stay doubled. Seed those nights in the same run.

--decide is how a person settles an old key that named more than one real roll call (below). Declined lines wait on the
state auditor reading them as a person's to decide (#689), like every --apply (the gate above). One manifest per repo per UTC day: their names then
sort by time, for this tool and the auditor, which both read a pair's latest decline by name.

Returns (#699): after the relabel, the nightly logs each old key the scraper sends again in
.windycivi/vote_key_returns.jsonl. A return is open until a manifest line for its (path, old_key, new_key) with
"settles_return": true and a night at or after the return's settles it; the relabel's own lines never do. This tool
reads the open ones as pending pairs (rule "returned") and settles each old key K in one of two ways:
- relabelled again: every line under K gets K's key now (the new key, or the end of its chain, as the nightly
  reads the manifests) and that key's id, so each becomes a later version of it; only dedupe_key and id change.
  Only when it's the same vote: every return of K since its last settle was "identical" on its night, every line
  under K is a version of the key's vote, and K's latest line is identical to the key's newest now. A K line that
  is no version of it stays open ("return_differs"): a person can --keep it (a roll call of its own) or leave it
  open. Every line a version but the key changed since, or a return logged against another version, is the same
  vote ("new_key_changed_since"): it stays open too, and --keep is wrong for it.
  Known limit: nothing yet lets a person name such a return as the same vote (a corrected count), or relabel K into
  another key whose vote it holds; that is a follow-up. Until then it stays open and readers count it twice.
  Checked first: K's lines all come after the key's first line, the key's lines are under one id, and with the
  current scrape, K isn't in it and the key is; this run relabels neither K nor the key in a plain pair; and the
  readers' count drops by one per returned vote. Its edits are listed once, on the line for the key they went
  to (else the latest return's line). One
  "relabelled" line with "settles_return": true, rule "returned" and the return's night for each open return of
  K (when the new key was renamed on while a return was open, K has two, and one relabel settles both);
- kept (--keep names the return's triple): K is a roll call of its own, and the nightly stops flagging it. Only
  manifest lines ("kept", "settles_return": true, the return's night) for each open return of K; no log edit.
A return that can't be settled stays open with no manifest line (the state auditor shows it); the summary says
why. A returns file line that doesn't read makes --apply refuse.
A kept return's line drops K whatever key it maps to by then, so K is its own again even after N -> M.

One relabel commit per repo: that is Tamara's exception to never-edited logs. A later run that would edit a repo's
vote logs again (a --decide after the relabel) refuses unless --relabel-again is given, and that flag needs her own
typed OK for that repo. Without it, a return that would be relabelled again is left open, and a renamed key the
nightly noted after the relabel stays pending ("waiting_relabel_again"), and the rest of the run goes on. Keeping (--keep, or a decision's keep alone) writes only manifest lines and needs
no flag.

A person's decisions (--decide): one line per old key K that named two (or more) real roll calls, one of
its lines the two glued together, as checked at the source: {"path", "old_key": K, "relabel_to": D,
"keep": [D2, ...], "superseded": [line numbers], "reason" (a code), "note", "checked"}. Every line under K gets
D's key, whatever its id; K's and D's lines all go under K's oldest id; only dedupe_key and id change, and no line
is dropped, so a glued line becomes an earlier version of D and D's newest line is what readers show. Each kept
key stays its own roll call; after the rewrite, a kept key whose id another key has gets a fresh one, made as the
writer's _unique_id makes one, "<plain id>~<hash>", always with the key in the hash. Before any edit, every
decision is checked: its superseded lines are under K, each once; K, D and the kept keys are distinct and all have
lines (a kept key with no lines here may be a noted pending or earlier kept pair of K's: it gets a kept line alone);
K has no line after D's first; D isn't already relabelled; no settled manifest line or other pending pair
involves its keys (but an earlier --keep of (K, a kept key), which agrees), and every pending pair of K is (K, D)
or (K, a kept key); no --keep line names K; K's first id is no other key's; each kept key's lines are under one
id; and, with the current scrape known (always on --apply), K isn't in it and D and
every kept key are. On purpose, a decision skips the other checks a plain pair gets from the renames file: it
needs no --rules for an opt-in rule (the person checked the source). Any failure, a line to change that doesn't
round-trip, a readers' count that doesn't drop by one per decision, or an id still shared refuses the whole run;
a plain pair in the same bill whose line doesn't round-trip is declined instead, and the decisions go on. An
old-key line left as D's (not superseded) that is a vote of another day than D's is a warning. The manifest gets one
"relabelled" (K, D) line with "decided_by": "person", "superseded_lines", "superseded_reason", the note and
"checked" (superseded is a field, never an action), and one "kept" (K, D2) line per kept key, even when the
renames file never noted (K, D2), but not again for a key kept earlier with --keep unless its id changes now. A decision already recorded in full is skipped, so a re-run does nothing.

Which pairs: the pending ones in `.windycivi/vote_key_renames.jsonl`, which the nightly writer fills with each
likely rename it saw with the whole night's scrape in view (utils/bill_guards.py; rules "added_day" and
"added_part"). A pair is pending until a manifest in `.windycivi/relabels/` lists its (path, old_key, new_key)
as relabelled or kept.

The seed (--seed-from): a repo whose rename night came before the nightly kept that file (nj-222, PR) has no
pairs in it. The seed replays that night from its own scrape instead:
- the night's scraper commit is the one whose commit time (%cI, what the nightly stamps as first_seen) is the
  night, as backfill_logs maps them; none, or more than one, stops the seed for the repo;
- its `_data/<state>/` vote files, sanitized as format's main.sh does (no `_id`, `scraped_at`), are filed into
  bills as format's file_votes files them, and each bill goes through the nightly's own select_new_votes with the
  log before that night, findings on;
- the replay must reproduce that night's logged lines byte for byte, in every bill, or the seed stops for the
  repo and lists the bills that differ. The runner read the files in its disk's order, which isn't recorded,
  and the order decides which of two new votes gets the plain id: a bill that differs in name order is tried in
  its other orders (up to MAX_REORDER votes), and one that gives the logged bytes exactly is that night's;
- its likely renames become renames-file lines marked "source": "seed" and "scrape_commit", appended in the
  same single commit as the relabel and the manifest (or alone, when nothing is relabelled). The opt-in rules'
  pairs are written too, so the state auditor shows them waiting on an OK. A dry run writes nothing.
The nights to seed are the ones a replay of the log alone finds renames on (or --night). That log-only replay
is also a cross-check: any pair it finds that neither the file nor the seed notes is listed. A blobless clone
of the scraper repo is enough: the night's vote blobs are fetched in one request. With --seed-from and no
--scrape, the current scrape is the clone's newest commit.

Each pair is re-checked against the whole log and the current raw scrape, and declined, with its code, when:
- it is ambiguous (two or more new keys could be the one old vote; "ambiguous"): a person decides;
- the old key is still in the current scrape, or the new key isn't ("old_key_still_scraped", "new_key_not_scraped");
- the new key's first line isn't of the pair's night, compared as times; new_id is only a hint
  ("n_has_earlier_lines", "new_key_night_differs");
- the old key has lines after the new key's first line (it came back: two roll calls; "old_key_returned");
- the old key's lines are under more than one id, not the ids noted, or the old id also holds a third key
  ("old_key_two_ids", "old_ids_differ", "old_id_third_key");
- another pending pair of the bill has the same old or new key, or the pair is part of a chain ("twins", "chain");
- the bill's readers' count (read_votes) wouldn't drop by exactly one per pair ("readers_count");
- a line to change doesn't round-trip through the writer's serializer ("no_round_trip"). Every edit is checked
  before anything is written, in a dry run too, so a pair a dry run would relabel is one --apply can write.

Two opt-in rules catch kinds the nightly rules don't. Their pairs are declined ("extra_rule", never in a
manifest) unless --rules names the rule, which is for an OK after checking them at the source. With --seed-from
they are found with the whole scrape in view and written to the renames file, on the nights named with --night
(NC's is 2026-11-28T16:32:02Z: the log-only replay that picks the nights finds only the applied rules' pairs).
--show-extra also lists them from a log replay, without a seed (never with --apply):
- "nc_roll_call_number": NC's `[S]-401` became `.../RollCallVoteTranscript/2025/S/401` in the scrape that also
  fixed its 12-hour clock (02:38 -> 14:38), so the writer's fallback (identifier, day, motion and time) missed;
- "motion_classification_only": an "added_part" pair whose vote differs only in `motion_classification` (PR's
  217, `["passage"]` -> `[]`).

The default is a dry run: nothing is written to the data repo (with --seed-from, the night's blobs are fetched into
the scraper clone, nothing else). --apply writes the files (each through a temp file and a rename, keeping every
other byte), the seeded lines and the manifest, and makes one commit, not pushed. It refuses unless:
- the checkout is clean, on main, and equal to origin's main at that moment (read with ls-remote);
- the current scrape is known (--scrape, a scraper checkout, or --seed-from) and trusted: it has vote files and
  every one of its `_data/<state>/` reads; the clone is its origin's newest commit; and its newest commit of
  `_data/<state>/` is the data repo's `.windycivi/last-processed-sha`. A scraper checkout is read from its
  commit, as --seed-from is, so a clone without its files checked out works and local edits don't count. A
  plain folder can't be matched to that file: refused on a repo that has it, a loud warning on one that
  doesn't. A dry run lists what fails;
- every line of the renames file reads, and the seed didn't stop;
- --auditor-ready is given (the gate), and no manifest was written today (UTC).

To publish: right before pushing, check that no format run of the repo is in progress or queued
(`gh run list -R <repo> --workflow format.yml --status in_progress`, then `--status queued`). A nightly that started
before the push pulls with a merge, and a conflict in a vote log would be committed with its markers. Push just
after a run has finished: fetch again, check that origin/main is still the commit before, and push without force.
If a nightly landed in between, reset to origin/main and run this again. After the push, check that the next
nightly's format run is green and that the logs it wrote read.
"""
from __future__ import annotations

import argparse
import contextlib
import itertools
import json
import os
import re
import subprocess
import sys
from collections import Counter
from datetime import datetime, timedelta, timezone
from pathlib import Path
from typing import Any, Optional

sys.path.insert(0, str(Path(__file__).resolve().parent))
from utils import log_jsonl as L  # noqa: E402
from utils import bill_guards as G  # noqa: E402
from utils.path_utils import BillFolders, build_bill_path  # noqa: E402
import backfill_logs as BL  # noqa: E402

APPLIED_RULES = ("added_day", "added_part")
EXTRA_RULES = ("nc_roll_call_number", "motion_classification_only")
MANIFEST_DIR = Path(".windycivi") / "relabels"
RENAMES = Path(".windycivi") / "vote_key_renames.jsonl"
RETURNS = Path(".windycivi") / "vote_key_returns.jsonl"  # the nightly's relabelled old keys that came back (#699)
REASONS = {
    "extra_rule": "an opt-in rule: not relabelled unless --rules enables it",
    "ambiguous": "two or more new keys could be the old vote; a person decides",
    "twins": "twins: another pair has the same old or new key",
    "chain": "chain: the key was renamed again",
    "key_missing": "a key is missing from the log",
    "n_has_earlier_lines": "the new key has lines before the noted night",
    "new_key_night_differs": "the new key's first line is after the noted night",
    "old_key_returned": "the old key came back after the rename (two roll calls)",
    "old_key_two_ids": "the old key's lines are under more than one id",
    "old_ids_differ": "the old key's id isn't the one noted",
    "old_id_third_key": "the old id also holds a third key",
    "old_key_still_scraped": "the old key is still in the current scrape",
    "new_key_not_scraped": "the new key isn't in the current scrape",
    "readers_count": "the bill's readers' count wouldn't drop by exactly one per pair",
    "no_such_bill": "no such bill in the repo",
    "no_round_trip": "a line to change doesn't round-trip through the writer's serializer, or the file's lines don't read one to one",
    "return_before_new_key": "the returned old key has a line before the new key's first line",
    "new_key_two_ids": "the new key's lines are under more than one id",
    "return_differs": "the returned old key's vote isn't identical to the new key's newest: it may be another roll "
                      "call (a person decides: --keep it if it's a roll call of its own, else it stays open; naming it as the "
                      "same vote isn't in this tool yet)",
    "new_key_changed_since": "the same vote as the new key, an earlier version of it (the new key was corrected "
                             "since, or the return was logged against another version): don't --keep it, which "
                             "would count it twice for good; it stays open until a person can name it (a follow-up)",
    "new_key_relabelled_now": "this run relabels the new key itself: settle the return in a later run",
    "waiting_relabel_again": "would edit the logs again after the relabel commit: only with --relabel-again, on "
                             "Tamara's own typed OK for this repo",
}
KEEP_REASON = "person_separate"  # a person's --keep: not a rename; the new key stays its own roll call
CODE = re.compile(r"[a-z_]{1,40}")
# Declines a manifest records ("action": "declined"): every reason but the opt-in extras, which wait on an OK.
MAX_REORDER = 7  # votes of one bill in one scrape: up to 5,040 orders tried


def bill_logs(repo: Path) -> list[Path]:
    return sorted(repo.glob(f"country:*/state:*/sessions/*/bills/*/{L.VOTE_EVENT_LOG_FILE}"))


def _nights(lines: list[dict[str, Any]]) -> list[tuple[int, int]]:
    """(start, end) of each run of lines with one first_seen."""
    runs: list[tuple[int, int]] = []
    for i, line in enumerate(lines):
        if runs and lines[runs[-1][0]].get("first_seen") == line.get("first_seen"):
            runs[-1] = (runs[-1][0], i + 1)
        else:
            runs.append((i, i + 1))
    return runs


def _when(value: Any) -> Optional[datetime]:
    try:
        return datetime.fromisoformat(str(value))
    except (TypeError, ValueError):
        return None


def _instant(value: Any) -> Optional[datetime]:
    """A first_seen or night as a UTC instant (no offset: UTC, as the writer's _utc), or None."""
    t = _when(str(value).replace("Z", "+00:00")) if value is not None else None
    return None if t is None else (t if t.tzinfo else t.replace(tzinfo=timezone.utc)).astimezone(timezone.utc)


def _nc_roll_call_number(key: str, other_key: str, vote: dict[str, Any], existing: list[dict[str, Any]],
                         tonight: list[dict[str, Any]]) -> bool:
    """NC's `[S]-401` -> `https://.../RollCallVoteTranscript/2025/S/401`, moved by exactly 12 hours (the clock
    fix): the writer already matches a form change by its fallback when the time didn't move."""
    m = re.fullmatch(r"\[([HS])\]-(\d+)", other_key)
    if not m or "://" not in key or not re.search(rf"/{m[1]}/{m[2]}$", key):
        return False
    old = L._under_key(existing, other_key)
    if not old or any(L._dedupe_key(v) == other_key for v in tonight):
        return False
    before, after = _when(old[-1]["vote_event"].get("start_date")), _when(vote.get("start_date"))
    if before is None or after is None or abs(after - before) != timedelta(hours=12):
        return False
    return L._squash(old[-1]["vote_event"].get("motion_text")) == L._squash(vote.get("motion_text"))


def _motion_classification_only(key: str, other_key: str, vote: dict[str, Any], existing: list[dict[str, Any]],
                                tonight: list[dict[str, Any]]) -> bool:
    """An "added_part" rename whose vote differs from the logged one only in motion_classification."""
    old = L._under_key(existing, other_key)
    if not old:
        return False
    newest = old[-1]["vote_event"]
    if L.vote_substance(vote) == L.vote_substance(newest):
        return False  # that one is "added_part" itself
    same = {**vote, "motion_classification": newest.get("motion_classification")}
    if L.vote_substance(same) != L.vote_substance(newest):
        return False
    return L._added_part(key, other_key, same, existing, [same if v is vote else v for v in tonight])


_EXTRA = {"nc_roll_call_number": _nc_roll_call_number, "motion_classification_only": _motion_classification_only}


MANIFEST_NAME = re.compile(r"^\d{4}-\d{2}-\d{2}-vote-keys-[0-9a-f]{7,40}\.jsonl$")


def manifest_name(head: str, now: Optional[datetime] = None) -> str:
    """`<UTC date>-vote-keys-<first 7 of the commit before>.jsonl`: the state auditor reads only names of this
    pattern (MANIFEST_NAME)."""
    return f"{(now or datetime.now(timezone.utc)).astimezone(timezone.utc).date().isoformat()}-vote-keys-{head[:7]}.jsonl"


ACTIONS = ("relabelled", "kept", "declined")


def manifest_lines_of(repo: Path) -> list[dict[str, Any]]:
    """Every line of the manifests the state auditor reads, by name (so by date), each with its file's name in
    "_manifest". A line without path, old_key, new_key and a known action stops the run, as the auditor refuses
    it: the two must never disagree about what is done."""
    out: list[dict[str, Any]] = []
    for manifest in sorted((repo / MANIFEST_DIR).glob("*.jsonl")):
        if MANIFEST_NAME.match(manifest.name):
            for n, e in enumerate(L.read_lines(manifest), start=1):
                if not (isinstance(e, dict) and e.get("action") in ACTIONS
                        and all(isinstance(e.get(f), str) and e[f] for f in ("path", "old_key", "new_key"))):
                    raise SystemExit(f"{MANIFEST_DIR / manifest.name}: line {n} can't be read: it needs path, old_key, "
                                     f"new_key and an action of {', '.join(ACTIONS)}")
                out.append({**e, "_manifest": manifest.name})
    return out


def done_triples(repo: Path) -> set:
    """The pairs a manifest settles: relabelled, or kept by a person. A declined line leaves its pair pending,
    for a person to decide in a later run."""
    return {_triple(e) for e in manifest_lines_of(repo) if e["action"] in ("relabelled", "kept")}


def kept_before(repo: Path) -> set:
    return {_triple(e) for e in manifest_lines_of(repo) if e["action"] == "kept"}


def declined_before(repo: Path) -> dict:
    """Each declined pair's latest reason in the manifests (by name, so by date, as the auditor reads them). A
    decline is written again only when its reason differs from that one."""
    return {_triple(e): e.get("reason") for e in manifest_lines_of(repo) if e["action"] == "declined"}


def read_keep(path: Path) -> list[dict[str, Any]]:
    """A person's --keep file: one {"path", "old_key", "new_key"} per line, with an optional "reason" (a code;
    default "person_separate") and "note". Each is a pair that is not a rename: its new key stays its own roll
    call."""
    out = []
    for n, raw in enumerate(path.read_text(encoding="utf-8").split("\n"), start=1):
        if not raw.strip():
            continue
        try:
            e = json.loads(raw)
        except ValueError:
            raise SystemExit(f"--keep: line {n} isn't JSON")
        if not (isinstance(e, dict) and all(isinstance(e.get(f), str) and e[f] for f in ("path", "old_key", "new_key"))):
            raise SystemExit(f"--keep: line {n} needs path, old_key and new_key")
        reason = e.get("reason", KEEP_REASON)
        if not (isinstance(reason, str) and CODE.fullmatch(reason)):
            raise SystemExit(f"--keep: line {n}: reason must be a code matching [a-z_]{{1,40}}")
        if not isinstance(e.get("note", ""), str):
            raise SystemExit(f"--keep: line {n}: note must be text")
        out.append({"path": e["path"], "old_key": e["old_key"], "new_key": e["new_key"], "reason": reason,
                    **({"note": e["note"]} if e.get("note") else {})})
    return out


def read_decisions(path: Path) -> list[dict[str, Any]]:
    """A person's --decide file: one case per line, for an old key K that named more than one real roll call:
    {"path", "old_key": K, "relabel_to": D, "keep": [D2, ...], "superseded": [line numbers], "reason" (a code),
    "note", "checked"}. Line numbers count the bill's logged lines from 1, as the manifest's do."""
    out = []
    for n, raw in enumerate(path.read_text(encoding="utf-8").split("\n"), start=1):
        if not raw.strip():
            continue
        try:
            e = json.loads(raw)
        except ValueError:
            raise SystemExit(f"--decide: line {n} isn't JSON")
        text = lambda v: isinstance(v, str) and bool(v)
        if not (isinstance(e, dict) and all(text(e.get(f)) for f in ("path", "old_key", "relabel_to"))):
            raise SystemExit(f"--decide: line {n} needs path, old_key and relabel_to")
        if not (isinstance(e.get("keep", []), list) and all(text(k) for k in e.get("keep", []))):
            raise SystemExit(f"--decide: line {n}: keep must be a list of keys")
        sup = e.get("superseded", [])
        if not (isinstance(sup, list) and all(isinstance(i, int) and not isinstance(i, bool) and i >= 1 for i in sup)):
            raise SystemExit(f"--decide: line {n}: superseded must be a list of line numbers")
        if len(set(sup)) != len(sup):
            raise SystemExit(f"--decide: line {n}: superseded names a line twice")
        if not (isinstance(e.get("reason"), str) and CODE.fullmatch(e["reason"])):
            raise SystemExit(f"--decide: line {n}: reason must be a code matching [a-z_]{{1,40}}")
        for f in ("note", "checked"):
            if not isinstance(e.get(f, ""), str):
                raise SystemExit(f"--decide: line {n}: {f} must be text")
        out.append({"path": e["path"], "old_key": e["old_key"], "relabel_to": e["relabel_to"], "keep": list(e.get("keep", [])),
                    "superseded": list(sup), "reason": e["reason"], "note": e.get("note", ""), "checked": e.get("checked", "")})
    seen: dict = {}
    for d in out:
        keys = (d["old_key"], d["relabel_to"], *d["keep"])
        if len(set(keys)) != len(keys):
            raise SystemExit(f"--decide: {d['path']} {d['old_key']}: the old key, relabel_to and the kept keys must be distinct keys")
        for key in keys:
            if (d["path"], key) in seen:
                raise SystemExit(f"--decide: {d['path']}: {key} is in two decisions")
            seen[(d["path"], key)] = True
    return out


def _already_decided(d: dict[str, Any], settled: list[dict[str, Any]]) -> Optional[str]:
    """The manifest that already records decision `d` in full (its relabel and every keep), or None."""
    here = {(e["old_key"], e["new_key"], e["action"]) for e in settled if e["path"] == d["path"]}
    rel = next((e for e in settled if e["path"] == d["path"] and e["action"] == "relabelled" and e.get("decided_by") == "person"
                and (e["old_key"], e["new_key"]) == (d["old_key"], d["relabel_to"])), None)  # a later settle line doesn't hide it
    if rel and all((d["old_key"], k, "kept") in here for k in d["keep"]):
        return rel["_manifest"]
    return None


def check_decision(d: dict[str, Any], lines: list[dict[str, Any]], settled: list[dict[str, Any]],
                   pairs: list[dict[str, Any]], keys: Optional[set] = None,
                   wanted: tuple = ()) -> Optional[str]:
    """Why decision `d` can't be applied to its bill's `lines`, or None. `settled` is every relabelled or kept
    manifest line, `pairs` the bill's pending pairs, `keys` the current scrape's keys (None: not known, a dry run
    without a scrape) and `wanted` the --keep triples."""
    k, dk, keeps = d["old_key"], d["relabel_to"], d["keep"]
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    at = lambda key: [i for i, x in enumerate(key_of) if x == key]
    if len({k, dk, *keeps}) != 2 + len(keeps):
        return "the old key, relabel_to and the kept keys must be distinct keys"
    if not at(k):
        return f"the old key {k} has no lines here"
    # A kept key with no lines here (a pair the renames file noted whose key never had lines here) can only be a pending or earlier kept
    # pair of K's: the decision settles it with a kept line alone.
    known = {p["new_key"] for p in pairs if p["old_key"] == k} | {
        e["new_key"] for e in settled if e["path"] == d["path"] and e["action"] == "kept" and e["old_key"] == k}
    gone = {key for key in keeps if not at(key) and key in known}
    for key in (dk, *keeps):
        if not at(key) and key not in gone:
            return f"{key} has no lines under this bill"
    for n in d["superseded"]:
        if n > len(lines) or key_of[n - 1] != k:
            return f"superseded line {n} isn't under the old key"
    if max(at(k)) > min(at(dk)):
        return "the old key has lines after relabel_to's first line"
    for key in keeps:
        if key not in gone and len({lines[i].get("id") for i in at(key)}) != 1:
            return f"the kept key {key}'s lines are under more than one id"
    mine = {k, dk, *keeps}
    for e in settled:
        if e["path"] == d["path"] and ({e["old_key"], e["new_key"]} & mine):
            if e["action"] == "kept" and e["old_key"] == k and e["new_key"] in keeps:
                continue  # kept earlier (--keep), as the decision keeps it: it agrees
            if e["action"] == "relabelled" and e["new_key"] == dk:
                return f"{dk} is already relabelled ({e['_manifest']})"
            return f"it conflicts with {e['action']} {e['old_key']} -> {e['new_key']} in {e['_manifest']}"
    for p in pairs:
        if p["old_key"] != k and ({p["old_key"], p["new_key"]} & mine):
            return f"it conflicts with the pending pair {p['old_key']} -> {p['new_key']}"
        if p["old_key"] == k and p["new_key"] not in mine:
            return (f"the pending pair {k} -> {p['new_key']} isn't in the decision: name it as relabel_to or in keep, "
                    f"or it would vanish unsettled")
    for path, old, new in wanted:
        if path == d["path"] and old == k:
            return f"--keep also names {k} (-> {new}): put a kept key in the decision's keep, not in --keep"
    if keys is not None:
        if k in keys:
            return "the old key is still in the current scrape: the next nightly would log it again as its own vote"
        for key in (dk, *keeps):
            if key not in keys and key not in gone:
                return f"{key} isn't in the current scrape"
    first_id = lines[at(k)[0]].get("id")
    if any(line.get("id") == first_id and key_of[i] not in mine for i, line in enumerate(lines)):
        return f"the old key's first id {first_id} is also another key's"
    return None


def _fresh_id(line: dict[str, Any], taken: set) -> str:
    """An id for `line` that no other key in its file has, in the writer's form "<plain legacy id>~<hash>", with
    the key always in the hash (and a count, until the id is free). The writer's own hash is of vote_keys, which
    two identical votes share: that's how a kept key came to share an id in data written before #685. With the key
    in it, the id isn't the one the writer would make for an identical vote, and it's the same on every run."""
    vote = line["vote_event"]
    plain = L.legacy_vote_id(vote)
    for n in itertools.count():
        cand = f"{plain}~{L._short_hash([L.vote_keys(vote), L._dedupe_key(vote), n])}"
        if cand not in taken:
            return cand
    raise AssertionError("unreachable")


def decided(lines: list[dict[str, Any]], d: dict[str, Any]) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """`lines` with decision `d` applied: every line under K gets D's key, whatever its id; K's and D's lines all
    go under K's oldest id; each kept key whose id another key now has gets a fresh one. Only dedupe_key and id
    change; no line is dropped or moved."""
    out = [json.loads(json.dumps(line)) for line in lines]
    k, dk = d["old_key"], d["relabel_to"]
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    one_id = lines[key_of.index(k)]["id"]
    d_raw = next(lines[i]["vote_event"]["dedupe_key"] for i, x in enumerate(key_of) if x == dk)
    relabels, reids = [], []
    for i, line in enumerate(out):
        if key_of[i] == k:
            line["vote_event"]["dedupe_key"] = d_raw
            relabels.append(i + 1)
        if key_of[i] in (k, dk) and line.get("id") != one_id:
            reids.append({"line": i + 1, "old_id": line.get("id")})
            line["id"] = one_id
    kept = {}
    for key in d["keep"]:
        mine = [i for i, x in enumerate(key_of) if x == key]
        others = {line.get("id") for i, line in enumerate(out) if key_of[i] != key}
        if not mine:  # no lines left under it: a kept line alone
            kept[key] = {"id": None, "reided_lines": [], "no_lines": True}
        elif out[mine[0]]["id"] in others:
            new = _fresh_id(out[mine[0]], others)
            kept[key] = {"id": new, "reided_lines": [{"line": i + 1, "old_id": out[i]["id"]} for i in mine]}
            for i in mine:
                out[i]["id"] = new
        else:
            kept[key] = {"id": out[mine[0]]["id"], "reided_lines": []}
    return out, {"id": one_id, "relabelled_lines": relabels, "reided_lines": reids, "kept": kept}


def shared_ids(lines: list[dict[str, Any]], keys: list[str]) -> list[str]:
    """The ids of `keys`' lines that another key in the file also has."""
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    by_id: dict = {}
    for i, line in enumerate(lines):
        by_id.setdefault(line.get("id"), set()).add(key_of[i])
    return sorted({line.get("id") for i, line in enumerate(lines) if key_of[i] in keys and len(by_id[line.get("id")]) > 1})


def take_kept(todo: dict[str, list[dict[str, Any]]], wanted: list[dict[str, Any]],
              kept_earlier: Optional[set] = None) -> list[dict[str, Any]]:
    """Take the pairs a person keeps out of `todo` (each must be pending). An ambiguous candidate is decided when
    every other candidate of its group (the finding's new_keys) is kept, in this run or in an earlier manifest:
    it is checked like any pair, without the ambiguous decline. So a choice made in one run still holds when the
    chosen candidate could only be relabelled in a later one."""
    wanted_at = {_triple(e): e for e in wanted}
    there = {_triple(p) for ps in todo.values() for p in ps}
    missing = [t for t in wanted_at if t not in there]
    if missing:
        path, k, n = missing[0]
        raise SystemExit(f"--keep: {len(missing)} pair(s) aren't pending, e.g. {path}: {k} -> {n}")
    kept_now = set(wanted_at) | set(kept_earlier or ())
    kept = []
    for bill, pairs in todo.items():
        pending_group: dict = {}
        for p in pairs:
            if p.get("vote") == "ambiguous":
                pending_group.setdefault(p["old_key"], set()).add(p["new_key"])
        left = []
        for p in pairs:
            if _triple(p) in wanted_at:
                kept.append({**p, **wanted_at[_triple(p)]})
                continue
            if p.get("vote") == "ambiguous":
                group = set(p.get("new_keys") or ()) | pending_group.get(p["old_key"], set())
                others = group - {p["new_key"]}
                if others and all((bill, p["old_key"], o) in kept_now for o in others):
                    p = {**p, "decided": f"a person kept the other candidate(s) ({', '.join(sorted(others))}); "
                                         f"this one is the only one left", "others": sorted(others)}
            left.append(p)
        todo[bill] = left
    return kept


def pending(repo: Path, extra_lines: Optional[list[dict[str, Any]]] = None, rules: tuple = ()) -> dict[str, list[dict[str, Any]]]:
    """The renames file's pairs (plus `extra_lines`, the seed's) that no manifest settles yet, by bill path. A pair
    of an opt-in rule (EXTRA_RULES) is "extra", listed and never relabelled, unless `rules` enables that rule."""
    done = done_triples(repo)
    out: dict[str, list[dict[str, Any]]] = {}
    for e in renames_file(repo) + list(extra_lines or []):
        if _triple(e) not in done:
            extra = e.get("rule") in EXTRA_RULES and e.get("rule") not in rules
            out.setdefault(e.get("path"), []).append({**e, "extra": extra})
    return out


def _triple(e: dict[str, Any]) -> tuple:
    return (e.get("path"), e.get("old_key"), e.get("new_key"))


def _jsonl_rows(path: Path):
    """Each non-blank line of `path` as text, or None for one that isn't strict UTF-8 (a torn byte counts as a line
    that doesn't read, never a crash), split on "\n" only as the writer appends them. Nothing for a missing file."""
    try:
        data = path.read_bytes()
    except FileNotFoundError:
        return
    for row in data.split(b"\n"):
        try:
            raw = row.decode("utf-8")
        except UnicodeDecodeError:
            yield None
            continue
        if raw.strip():
            yield raw


def _json_or_none(raw: Optional[str]) -> Any:
    try:
        return None if raw is None else json.loads(raw)
    except ValueError:
        return None


def read_renames(repo: Path) -> tuple[list[dict[str, Any]], int]:
    """(the renames file's lines that read, the number that don't), split on "\n" only as the writer appends
    them (a key may hold U+2028 or U+0085), each decoded alone. The writer skips a line that doesn't read; --apply
    refuses."""
    out, bad = [], 0
    for raw in _jsonl_rows(repo / RENAMES):
        e = _json_or_none(raw)
        if isinstance(e, dict):
            out.append(e)
        else:
            bad += 1
    return out, bad


def read_returns(repo: Path) -> tuple[list[dict[str, Any]], int]:
    """(the returns file's lines that read as a return, the number that don't), split on "\n" only, each decoded
    alone (a torn byte is a line that doesn't read, and --apply refuses)."""
    out, bad = [], 0
    for raw in _jsonl_rows(repo / RETURNS):
        e = _json_or_none(raw)
        if isinstance(e, dict) and all(isinstance(e.get(k), str) and e.get(k) for k in ("path", "old_key", "new_key")) \
                and _instant(e.get("night")) is not None:
            out.append(e)
        else:
            bad += 1
    return out, bad


def unsettled_returns(repo: Path, returns: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The returns no manifest settles yet, one per (path, old_key, new_key), with its latest night. A return is
    settled only by a relabelled or kept manifest line for its triple with "settles_return": true and a night at
    or after the return's, as the state auditor reads it: the relabel's own lines never settle one (a return's
    night is a scrape's commit time, which needn't come after the rename night). A return logged again after its
    settle ("after_settle": that manifest's name, #699) is settled only by a line with "settles_after" equal to it;
    one without after_settle only by a line without settles_after. One per (triple, after_settle)."""
    return [max(rs, key=lambda r: _instant(r["night"])) for rs in open_returns_by(repo, returns).values()]


def open_returns_by(repo: Path, returns: list[dict[str, Any]]) -> dict:
    """{(path, old_key, new_key, after_settle): every return of it no manifest settles yet, in file order}."""
    settled: dict = {}
    for e in manifest_lines_of(repo):
        when = _instant(e.get("night"))
        if e["action"] in ("relabelled", "kept") and e.get("settles_return") is True and when is not None:
            ident = (*_triple(e), e.get("settles_after"))
            settled[ident] = max(when, settled.get(ident, when))
    out: dict = {}
    for r in returns:
        ident, when = (*_triple(r), r.get("after_settle")), _instant(r["night"])
        if ident in settled and settled[ident] >= when:
            continue
        out.setdefault(ident, []).append(r)
    return out


def check_return(lines: list[dict[str, Any]], r: dict[str, Any], keys: Optional[set]) -> Optional[str]:
    """The REASONS code why old key K (`r`'s old_key), back after a relabel, can't be relabelled again into `r`'s
    new_key (K's key now), or None."""
    k, n = r["old_key"], r["new_key"]
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    ks, ns = [i for i, x in enumerate(key_of) if x == k], [i for i, x in enumerate(key_of) if x == n]
    if not ks or not ns:
        return "key_missing"
    if min(ks) < min(ns):
        return "return_before_new_key"
    if len({lines[i].get("id") for i in ns}) != 1:
        return "new_key_two_ids"
    if keys is not None:
        if k in keys:
            return "old_key_still_scraped"
        if n not in keys:
            return "new_key_not_scraped"
    return None


def returned_back(lines: list[dict[str, Any]], r: dict[str, Any]) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """`lines` with return `r` relabelled again: every line under the old key gets the new key and the new key's
    id, so each becomes a later version of it (readers show the newest); line order and first_seen stay, and only
    dedupe_key and id change."""
    k, n = r["old_key"], r["new_key"]
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    new_id = next(lines[i].get("id") for i in range(len(lines)) if key_of[i] == n)
    n_raw = next(lines[i]["vote_event"]["dedupe_key"] for i in range(len(lines)) if key_of[i] == n)  # as logged
    out, changed, reided = [], [], []
    for i, line in enumerate(lines):
        if key_of[i] == k:
            changed.append(i + 1)
            if line.get("id") != new_id:
                reided.append({"line": i + 1, "old_id": line.get("id")})
            line = {**line, "id": new_id, "vote_event": {**line["vote_event"], "dedupe_key": n_raw}}
        out.append(line)
    return out, {"id": new_id, "relabelled_lines": changed, "reided_lines": reided}


def renames_file(repo: Path) -> list[dict[str, Any]]:
    return read_renames(repo)[0]


def relabelled_nights(repo: Path) -> dict:
    """Each night a manifest already relabelled pairs of (as an instant), with the first such manifest's name."""
    out: dict = {}
    for e in manifest_lines_of(repo):
        when = _instant(e.get("night"))
        if e["action"] == "relabelled" and when is not None and e.get("settles_return") is not True:
            out.setdefault(when, e["_manifest"])  # a settle's night is a return's, not a relabelled night
    return out


def log_pairs(lines: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The nightly rules (_likely_rename) replayed on one bill's log alone, night by night: each night's lines
    are tonight's votes. Only a cross-check: the log holds only what changed, so it can't see the whole scrape."""
    pairs = []
    for start, end in _nights(lines):
        existing, night = lines[:start], lines[start:end]
        tonight = [line.get("vote_event") or {} for line in night]
        for i, line in enumerate(night):
            vote = line.get("vote_event") or {}
            seen = existing + night[:i]
            if not L._dedupe_key(vote) or L._find_vote(seen, vote) is not None:
                continue
            found = L._likely_rename(seen, vote, tonight)
            if found is not None:
                pairs.append({**found, "night": G._utc(line.get("first_seen"))})
    return pairs


def detect_extra(lines: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The extra kinds (_EXTRA) in one bill's log, replayed night by night: each night's lines are tonight's votes
    and the lines before it the log (the log holds only what changed, so this is weaker than the nightly's view)."""
    pairs = []
    for start, end in _nights(lines):
        existing, night = lines[:start], lines[start:end]
        tonight = [line.get("vote_event") or {} for line in night]
        for i, line in enumerate(night):
            vote = line.get("vote_event") or {}
            key = L._dedupe_key(vote)
            seen = existing + night[:i]
            if not key or L._find_vote(seen, vote) is not None or L._likely_rename(seen, vote, tonight) is not None:
                continue
            done: set = set()
            for other in reversed(seen):
                other_key = L._dedupe_key(other.get("vote_event") or {})
                if not other_key or other_key == key or other_key in done:
                    continue
                done.add(other_key)
                rule = next((r for r, test in _EXTRA.items() if test(key, other_key, vote, seen, tonight)), None)
                if rule:
                    newest = L._under_key(seen, other_key)[-1]["vote_event"]
                    same = L.vote_substance(newest) == L.vote_substance(vote)
                    pairs.append({"old_key": other_key, "new_key": key, "rule": rule,
                                  "vote": "identical" if same else "differs", "night": line.get("first_seen"),
                                  "extra": True})
                    break
    return pairs


# --------------------------------------------------------------------------
# The seed: a rename night from before the nightly kept the renames file
# --------------------------------------------------------------------------


def night_commit(scraper: Path, state: str, night: str) -> tuple[Optional[str], Optional[str]]:
    """(sha, None) of the one scraper commit whose commit time (%cI, what the nightly stamps as first_seen:
    action.yml) is `night`, as backfill_logs maps them; (None, why) when none or several are."""
    want = _instant(night)
    hits = [sha for sha, when in BL.scrape_commits(scraper, state) if _instant(when) == want]
    if len(hits) == 1:
        return hits[0], None
    return None, (f"no scraper commit at {night}" if not hits
                  else f"{len(hits)} scraper commits at {night}: {', '.join(h[:12] for h in hits)}")


def _fetch_missing(scraper: Path, sha: str, blobs: list[str]) -> None:
    """In a blobless clone, fetch the ones of `blobs` (in commit `sha`'s tree) it lacks, in one request:
    reading them one by one would fetch each on its own (minutes for one night). The missing ones are listed
    from the commit's tree with --missing=print, which fetches nothing (naming a blob directly would)."""
    out = subprocess.run(["git", "-C", str(scraper), "rev-list", "--objects", "--missing=print", "--no-walk", sha],
                         capture_output=True, text=True, check=True)
    missing = sorted({line[1:] for line in out.stdout.splitlines() if line.startswith("?")} & set(blobs))
    if missing:
        subprocess.run(["git", "-C", str(scraper), "-c", "fetch.negotiationAlgorithm=noop", "fetch", "-q", "--no-tags",
                        "--no-write-fetch-head", "--filter=blob:none", "origin", "--stdin"],
                       input="\n".join(missing) + "\n", check=True, capture_output=True, text=True)


def sanitized(value: Any) -> Any:
    """`value` without any "_id" or "scraped_at" key, at any depth: what format's main.sh does to every file
    before the formatter reads it (jq 'del(..|._id?, .scraped_at?)')."""
    if isinstance(value, dict):
        return {k: sanitized(v) for k, v in value.items() if k not in ("_id", "scraped_at")}
    if isinstance(value, list):
        return [sanitized(v) for v in value]
    return value


def scrape_votes(scraper: Path, sha: str, state: str) -> tuple[list[tuple[str, dict]], list[str]]:
    """(name, vote) of each vote_event file in `_data/<state>/` at `sha` (the files the nightly reads: that
    folder, not below it), by name, sanitized as main.sh does, and the names that don't read."""
    files = [(blob, name) for blob, name in BL.scrape_files(scraper, sha, state) if name.startswith("vote_event_")]
    _fetch_missing(scraper, sha, [blob for blob, _ in files])
    names = {}
    for blob, name in files:
        names.setdefault(blob, []).append(name)
    reader = BL.Blobs(scraper)
    parsed = {}
    try:
        for blob, raw in reader.read_many(sorted(names)):
            try:
                parsed[blob] = json.loads(raw)
            except ValueError:
                parsed[blob] = None
    finally:
        reader.close()
    votes, unreadable = [], []
    for blob, name in files:
        if parsed[blob] is None:
            unreadable.append(name)
        else:
            votes.append((name, sanitized(parsed[blob])))
    return votes, unreadable


def _raw_lines(path: Path) -> list[bytes]:
    return [r for r in path.read_bytes().split(b"\n") if r.strip()] if path.exists() else []


def _unique_id_before_685(line: dict[str, Any], taken: set, identity: Any) -> None:
    """The writer's id rule before #685 (merged 2027-01-01T14:18:06Z): the plain id if free, else it plus "~" and
    the hash of `identity`, even when that id is taken too (two identical new votes then shared one). Every rename
    night logged so far was written by it."""
    if line["id"] in taken:
        line["id"] = f"{line['id']}~{L._short_hash(identity)}"
    taken.add(line["id"])


# The writer's id rules, tried in this order when a night is replayed: the bytes show which one logged it.
ID_RULES = (("current", L._unique_id), ("before_685", _unique_id_before_685))


@contextlib.contextmanager
def _id_rule(rule: Any):
    """select_new_votes with `rule` as the writer's _unique_id, for a replay only."""
    saved = L._unique_id
    L._unique_id = rule
    try:
        yield
    finally:
        L._unique_id = saved


def seed_night(repo: Path, state: str, night: str, sha: str, votes: list[tuple[str, dict]]) -> dict[str, Any]:
    """Replay one night's scrape through the nightly's own select_new_votes, filed into bills as format's
    file_votes files them, and check it reproduces that night's logged lines byte for byte. Returns the
    report: "pairs" (renames-file lines, marked "source": "seed" and the scrape commit), "differences"
    (none, or the pairs aren't to be trusted) and counts. Each bill is replayed with the writer's current id rule,
    then with the one from before #685 (ID_RULES): a bill counts as reproduced only when one of them gives the
    logged bytes exactly, and "bills_by_id_rule" says which."""
    want = _instant(night)
    sessions = {p.name for p in repo.glob("country:*/state:*/sessions/*") if p.is_dir()}
    by_bill: dict[Path, list] = {}
    skipped = 0
    for _name, data in votes:
        if not data.get("bill_identifier") or data.get("legislative_session") not in sessions:
            skipped += 1  # format records these as errors, or routes them to another session's repo
            continue
        bill_dir = build_bill_path(repo, state, data["legislative_session"], data["bill_identifier"])
        by_bill.setdefault(bill_dir, []).append(data)
    folders = BillFolders()
    by_target: dict[Path, list] = {}
    for bill_dir, datas in by_bill.items():
        by_target.setdefault(folders.resolve(bill_dir)[0], []).extend(datas)
    differences: list[dict[str, Any]] = []
    findings: list[dict[str, Any]] = []
    replayed = set()
    reproduced = reordered = 0
    by_rule: Counter = Counter()
    for bill_dir, datas in sorted(by_target.items()):
        path = bill_dir / L.VOTE_EVENT_LOG_FILE
        lines, raw = L.read_lines(path), _raw_lines(path)
        at = [_instant(line.get("first_seen")) for line in lines]
        start = next((i for i, t in enumerate(at) if t is not None and t >= want), len(lines))
        end = start
        while end < len(lines) and at[end] == want:
            end += 1
        stamp = lines[start].get("first_seen") if end > start else night
        existing = lines[:start]

        def replay(order: list[dict], rule: Any) -> tuple[list[bytes], list[dict[str, Any]], list[dict[str, Any]]]:
            tonight = [L.vote_event_line(json.loads(json.dumps(d)), stamp) for d in order]
            found: list[dict[str, Any]] = []
            with _id_rule(rule):
                added = L.order_batch(L.select_new_votes(existing, {l.get("id") for l in existing}, tonight, state,
                                                         findings=found), "vote_event")
            return [L.dumps(line).encode("utf-8") for line in added], found, tonight

        bill = "/".join(bill_dir.relative_to(repo).parts)
        replayed.add(bill)
        first = None
        for name, rule in ID_RULES:
            got, found, tonight = replay(datas, rule)
            if got != raw[start:end] and len(datas) <= MAX_REORDER:
                # The nightly read the scrape in os.listdir order (the runner disk's hash order, not recorded),
                # and which of two new votes gets the plain id and which "~hash" follows it. Another order of
                # this bill's votes that gives the logged bytes exactly is that night's.
                for order in itertools.permutations(datas):
                    tried = replay(list(order), rule)
                    if tried[0] == raw[start:end]:
                        got, found, tonight = tried
                        reordered += 1
                        break
            if got == raw[start:end]:
                by_rule[name] += 1
                break
            first = first or (got, found, tonight)
        else:
            got, found, tonight = first  # no rule reproduces it: report the current rule's replay
        if got != raw[start:end]:
            differences.append({"path": bill, "logged": end - start, "replayed": len(got),
                                "first_difference": next((i for i, (a, b) in enumerate(zip(got, raw[start:end])) if a != b),
                                                         min(len(got), end - start))})
        else:
            reproduced += len(got)
        for f in found:
            f.setdefault("path", bill)
        findings += found
        # The opt-in rules' pairs too: written to the renames file like the others, so the state auditor sees
        # them waiting; relabelled only when --rules enables the rule.
        findings += [{**e, "path": bill} for e in _seed_extra(existing, tonight)]
    for path in bill_logs(repo):
        bill = "/".join(path.parent.relative_to(repo).parts)
        if bill not in replayed:
            n = sum(1 for line in L.read_lines(path) if _instant(line.get("first_seen")) == want)
            if n:
                differences.append({"path": bill, "logged": n, "replayed": 0, "first_difference": 0,
                                    "why": "logged that night, but no vote of the scrape is filed there"})
    pairs = []
    for f in findings:
        if f.get("kind") != "likely_rename":
            continue
        e = {**{k: f.get(k) for k in G.RENAME_FIELDS}, "state": state}
        p = str(e["path"] or "")
        e["session"] = p.split("/sessions/", 1)[1].split("/", 1)[0] if "/sessions/" in p else None
        e["night"] = G._utc(f.get("first_seen"), night)
        e.update(source="seed", scrape_commit=sha)
        pairs.append(e)
    return {"night": G._utc(night), "scrape_commit": sha, "votes_in_scrape": len(votes), "votes_skipped": skipped,
            "bills_replayed": len(replayed), "lines_reproduced": reproduced, "bills_in_another_file_order": reordered,
            "bills_by_id_rule": dict(sorted(by_rule.items())),
            "differences": differences,
            "pairs": pairs}


def _seed_extra(existing: list[dict[str, Any]], tonight: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The opt-in extra kinds (_EXTRA) with the whole scrape in view: for a vote that matches nothing logged and
    isn't a likely rename. new_id is left out: it is only a hint, and the seed doesn't log the line."""
    scraped = [line["vote_event"] for line in tonight]
    out = []
    for line in tonight:
        vote = line["vote_event"]
        key = L._dedupe_key(vote)
        if not key or L._find_vote(existing, vote) is not None or L._likely_rename(existing, vote, scraped) is not None:
            continue
        done: set = set()
        for other in reversed(existing):
            other_key = L._dedupe_key(other.get("vote_event") or {})
            if not other_key or other_key == key or other_key in done:
                continue
            done.add(other_key)
            rule = next((r for r, test in _EXTRA.items() if test(key, other_key, vote, existing, scraped)), None)
            if rule:
                old = L._under_key(existing, other_key)
                same = L.vote_substance(old[-1]["vote_event"]) == L.vote_substance(vote)
                out.append({"kind": "likely_rename", "id": old[-1].get("id"),
                            "old_ids": list(dict.fromkeys(l.get("id") for l in old)), "old_key": other_key,
                            "new_key": key, "new_keys": [key], "rule": rule, "bill": line.get("bill_id"),
                            "vote": "identical" if same else "differs", "first_seen": line.get("first_seen")})
                break
    return out


def seed(repo: Path, scraper: Path, state: str, nights: list[str]) -> dict[str, Any]:
    """Seed the given nights, oldest first. Stops for the repo (no pairs) at the first night with no single
    scraper commit, or whose replay doesn't reproduce the log byte for byte."""
    report: dict[str, Any] = {"scraper": str(scraper), "nights": [], "stopped": None, "pairs": []}
    for night in sorted(set(nights), key=lambda n: _instant(n) or datetime.min.replace(tzinfo=timezone.utc)):
        sha, why = night_commit(scraper, state, night)
        if sha is None:
            report["stopped"] = why
            break
        votes, unreadable = scrape_votes(scraper, sha, state)
        one = seed_night(repo, state, night, sha, votes)
        one["unreadable_files"] = len(unreadable)
        report["nights"].append({k: v for k, v in one.items() if k != "pairs"} | {"pairs": len(one["pairs"])})
        if one["differences"]:
            report["stopped"] = f"the replay of {night} ({sha[:12]}) doesn't reproduce the log in {len(one['differences'])} bill(s)"
            break
        report["pairs"] += one["pairs"]
    if report["stopped"]:
        report["pairs"] = []
    return report


def relabelled(lines: list[dict[str, Any]], pairs: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], dict]:
    """`lines` with each pair's old key relabelled and its new key's lines under the old id, and per pair the
    line numbers (1-based) changed."""
    out = [json.loads(json.dumps(line)) for line in lines]
    changes: dict[int, dict] = {}
    for n, pair in enumerate(pairs):
        old_id = pair["id"]
        new_raw = next(l["vote_event"]["dedupe_key"] for l in lines if L._dedupe_key(l.get("vote_event") or {}) == pair["new_key"])
        relabels, reids = [], []
        for i, line in enumerate(out):
            key = L._dedupe_key(line.get("vote_event") or {})
            if key == pair["old_key"]:
                line["vote_event"]["dedupe_key"] = new_raw
                relabels.append(i + 1)
            elif key == pair["new_key"] and line.get("id") != old_id:
                reids.append({"line": i + 1, "old_id": line.get("id")})
                line["id"] = old_id
        changes[n] = {"relabelled_lines": relabels, "reided_lines": reids}
    return out, changes


def check(path: Path, lines: list[dict[str, Any]], pairs: list[dict[str, Any]],
          scrape_keys: Optional[set]) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """(accepted, declined) for one bill's pairs, each with its old id or decline reason."""
    key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
    old_keys = Counter(p["old_key"] for p in pairs)
    new_keys = Counter(p["new_key"] for p in pairs)
    accepted, declined = [], []
    for pair in pairs:
        k, n = pair["old_key"], pair["new_key"]
        k_at = [i for i, x in enumerate(key_of) if x == k]
        n_at = [i for i, x in enumerate(key_of) if x == n]
        ids = {lines[i].get("id") for i in k_at}
        reason = None
        n_first = lines[n_at[0]].get("first_seen") if n_at else None
        if pair.get("extra"):
            reason = "extra_rule"
        elif pair.get("vote") == "ambiguous" and not pair.get("decided"):
            reason = "ambiguous"
        elif old_keys[k] > 1 or new_keys[n] > 1:
            reason = "twins"
        elif k in new_keys or n in old_keys:
            reason = "chain"
        elif not k_at or not n_at:
            reason = "key_missing"
        elif _instant(n_first) != _instant(pair.get("night")):
            first, night = _instant(n_first), _instant(pair.get("night"))
            reason = "n_has_earlier_lines" if first and night and first < night else "new_key_night_differs"
        elif max(k_at) > min(n_at):
            reason = "old_key_returned"
        elif len(ids) != 1:
            reason = "old_key_two_ids"
        elif pair.get("old_ids") is not None and set(pair["old_ids"]) != ids:
            reason = "old_ids_differ"
        elif any(line.get("id") in ids and key_of[i] not in (k, n) for i, line in enumerate(lines)):
            reason = "old_id_third_key"
        elif scrape_keys is not None and k in scrape_keys:
            reason = "old_key_still_scraped"
        elif scrape_keys is not None and n not in scrape_keys:
            reason = "new_key_not_scraped"
        if reason:
            declined.append({**pair, "code": reason, "reason": REASONS[reason]})
        else:
            accepted.append({**pair, "id": next(iter(ids))})
    if accepted:
        after, _ = relabelled(lines, accepted)
        before_n, after_n = len(L.read_votes_of(lines)), len(L.read_votes_of(after))
        if before_n - after_n != len(accepted):
            declined += [{**p, "code": "readers_count",
                          "reason": f"readers would read {before_n} -> {after_n} votes, not one fewer per pair"}
                         for p in accepted]
            accepted = []
    return accepted, declined


def scrape_keys_of(folder: Path, state: Optional[str] = None) -> tuple[set, list[str], int]:
    """(the current scrape's keys, the names of its vote files that don't read, how many vote files): the `vote_event_*.json` files
    of a scraper checkout's `_data/<state>/` (that folder, not below it, as the nightly reads), or of `folder`
    itself when it has no such folder."""
    inner = folder / "_data" / state if state else None
    if inner is not None and inner.is_dir():
        folder = inner
    keys, bad = set(), []
    files = sorted(folder.glob("vote_event_*.json"))
    for f in files:
        try:
            vote = json.loads(f.read_text(encoding="utf-8"))
        except (ValueError, OSError):
            vote = None
        if not isinstance(vote, dict):
            bad.append(f.name)
            continue
        key = L._dedupe_key(vote)
        if key:
            keys.add(key)
    return keys, bad, len(files)


def scrape_problems(repo: Path, clone: Optional[Path], state: Optional[str], unreadable: list[str],
                    plain_folder: bool, files: int = 1) -> list[str]:
    """Why the current scrape can't be trusted as today's, for --apply (a dry run lists them): a vote file that
    doesn't read (its key can't be checked); a scraper clone behind its origin; or a scrape whose newest commit
    of `_data/<state>/` isn't the one the data repo last processed (.windycivi/last-processed-sha)."""
    out = []
    if not files:
        out.append(f"the current scrape has no vote files (in _data/{state}/ or the folder itself)")
    if unreadable:
        out.append(f"{len(unreadable)} vote file(s) of the current scrape don't read (e.g. {unreadable[0]}): their keys can't be checked")
    marker = repo / ".windycivi" / "last-processed-sha"
    processed = marker.read_text(encoding="utf-8").strip() if marker.exists() else None
    if clone is not None:
        why = _clone_current(clone)
        if why:
            out.append(why)
        try:
            newest = _git(clone, "log", "-1", "--format=%H", "--", f"_data/{state}/") or None
        except subprocess.CalledProcessError:
            newest = None
        if processed is None:
            out.append("the data repo has no .windycivi/last-processed-sha: the scrape can't be matched to what it holds")
        elif newest != processed:
            out.append(f"the scrape's newest commit of _data/{state}/ ({(newest or 'none')[:12]}) isn't the one the data "
                       f"repo last processed ({processed[:12]}): a nightly is due, or the clone is stale")
    elif plain_folder and processed is not None:
        out.append("--scrape is a plain folder, so it can't be matched to the data repo's last-processed-sha: pass the scraper checkout")
    return out


PLAIN_NO_MARKER = ("WARNING: --scrape is a plain folder and the data repo has no .windycivi/last-processed-sha, so "
                   "nothing shows this folder is the scrape the repo holds. Every real data repo has that file: use "
                   "--seed-from or a scraper checkout there.")


def _git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()


def _ready_to_apply(repo: Path) -> Optional[str]:
    """Why --apply must not run now, or None."""
    try:
        if _git(repo, "status", "--porcelain"):
            return "the checkout has uncommitted changes"
        if _git(repo, "rev-parse", "--abbrev-ref", "HEAD") != "main":
            return "the checkout isn't on main"
        remote = _git(repo, "ls-remote", "origin", "refs/heads/main").split()
    except subprocess.CalledProcessError as e:
        return f"git failed: {e.stderr.strip() or e}"
    if not remote or remote[0] != _git(repo, "rev-parse", "HEAD"):
        return "the checkout isn't origin's main right now (a nightly may have landed): fetch, reset to origin/main, run again"
    return None


def _clone_current(clone: Path) -> Optional[str]:
    """Why the scraper clone isn't its origin's newest commit (so not the current scrape), or None."""
    try:
        remote = _git(clone, "ls-remote", "origin", "HEAD").split()
        head = _git(clone, "rev-parse", "HEAD")
    except subprocess.CalledProcessError as e:
        return f"git failed in the scraper clone: {e.stderr.strip() or e}"
    if not remote or remote[0] != head:
        return "the scraper clone isn't its origin's newest commit: clone it again"
    return None


def _planned(path: Path, lines: list[dict[str, Any]], after: list[dict[str, Any]]) -> Optional[bytes]:
    """`path`'s new bytes, with only the lines that differ changed and every other byte kept (blank lines, a
    missing last newline). None if its non-blank lines aren't its logged lines one to one, or if a line to
    change doesn't round-trip through the writer's serializer."""
    raw = path.read_bytes().split(b"\n")
    at = [i for i, r in enumerate(raw) if r.strip()]
    if len(at) != len(lines):
        return None
    for j, (a, b) in enumerate(zip(lines, after)):
        if a != b:
            if L.dumps(a).encode("utf-8") != raw[at[j]]:
                return None
            raw[at[j]] = L.dumps(b).encode("utf-8")
    return b"\n".join(raw)


def _write(path: Path, data: bytes) -> None:
    """Replace `path` with `data` through a temp file and a rename, keeping its mode."""
    tmp = path.with_name(path.name + ".relabel-tmp")
    tmp.write_bytes(data)
    os.chmod(tmp, path.stat().st_mode)
    os.replace(tmp, path)


def repo_state(repo: Path) -> Optional[str]:
    states = {p.name.split(":", 1)[1] for p in repo.glob("country:*/state:*")}
    return states.pop() if len(states) == 1 else None


def _append_renames(repo: Path, entries: list[dict[str, Any]]) -> None:
    """Append seeded pairs to the renames file as the writer does (sort_keys, a fresh line after a file with
    no final newline)."""
    path = repo / RENAMES
    text = path.read_text(encoding="utf-8") if path.exists() else ""
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "a", encoding="utf-8") as out:
        if text and not text.endswith("\n"):
            out.write("\n")
        out.writelines(json.dumps(e, ensure_ascii=False, sort_keys=True) + "\n" for e in entries)


GATE_PRS = ("#689 (the state auditor's declined handling), #690 (the conflict guard), the returned-old-key "
            "follow-up to #684 and the auditor's returns reader")
APPLY_GATE = (f"not applied (nothing written): no --apply on any repo until {GATE_PRS} have all merged. Until then "
              "the auditor would count declined pairs as done, and an old key that comes back after the relabel "
              "would go unseen. Once they have, run again with --auditor-ready.")


def run(repo: Path, scrape: Optional[Path], extra: bool = False, apply: bool = False,
        seed_from: Optional[Path] = None, nights: Optional[list[str]] = None,
        auditor_ready: bool = False, keep: Optional[Path] = None, rules: tuple = (),
        now: Optional[datetime] = None, decide: Optional[Path] = None, relabel_again: bool = False) -> dict[str, Any]:
    repo = repo.resolve()
    state = repo_state(repo)
    unknown = [r for r in rules if r not in EXTRA_RULES]
    if unknown:
        raise SystemExit(f"--rules: {', '.join(unknown)} isn't an opt-in rule ({', '.join(EXTRA_RULES)})")
    if apply:
        if not auditor_ready:
            raise SystemExit(APPLY_GATE)
        if extra:
            raise SystemExit("--apply never applies the extra rules: run it without --show-extra")
        if scrape is None and seed_from is None:
            raise SystemExit("--apply needs --scrape (or --seed-from): the log alone can't tell an old key that is gone from one still scraped unchanged")
        why = _ready_to_apply(repo)
        if why:
            raise SystemExit(f"not applied: {why}")
    wanted = read_keep(keep) if keep is not None else []
    decisions = read_decisions(decide) if decide is not None else []
    report: dict[str, Any] = {"repo": str(repo), "state": state, "scrape": str(scrape) if scrape else None, "bills": 0,
                              "votes_before": 0, "votes_after": 0, "accepted": [], "declined": [], "seed": None,
                              "log_only_not_noted": []}
    logs = bill_logs(repo)
    all_lines = {"/".join(path.parent.relative_to(repo).parts): (path, L.read_lines(path)) for path in logs}
    # The cross-check: what the nightly rules find in the log alone.
    from_log = [{**p, "path": b} for b, (_, lines) in all_lines.items() for p in log_pairs(lines)]
    noted_lines, report["renames_unreadable"] = read_renames(repo)
    returns_read, report["returns_unreadable"] = read_returns(repo)
    known = {_triple(e) for e in noted_lines} | done_triples(repo)
    seeded: list[dict[str, Any]] = []
    keys, unreadable, files = None, [], 1
    if scrape is not None and (scrape / ".git").exists():
        # A scraper checkout is read from its commit, as --seed-from is: a clone without its files checked out
        # still has them, and local edits to the working tree don't count.
        if state is None:
            raise SystemExit("--scrape: the repo must hold exactly one state")
        head = _git(scrape, "rev-parse", "HEAD")
        votes, unreadable = scrape_votes(scrape.resolve(), head, state)
        keys, files = {L._dedupe_key(v) for _, v in votes} - {""}, len(votes) + len(unreadable)
        report["scrape"] = f"{scrape} at {head[:12]}"
    elif scrape is not None:
        keys, unreadable, files = scrape_keys_of(scrape, state)
    if seed_from is not None:
        seed_from = seed_from.resolve()
        if state is None:
            raise SystemExit("--seed-from: the repo must hold exactly one state")
        asked = nights or sorted({p["night"] for p in from_log if _triple(p) not in known})
        if not asked:
            # The log-only replay finds only the applied rules' nights: an opt-in rule's night must be named.
            report["seed_warning"] = ("the log-only replay found no night to seed and no --night was given, so "
                                      "nothing was seeded; an opt-in rule's night must be named (NC's: "
                                      "--night 2026-11-28T16:32:02Z)")
            print(f"WARNING: --seed-from: {report['seed_warning']}", file=sys.stderr)
        # A night already relabelled can't be replayed (its lines changed), and needs no seed: its pairs were
        # added to the renames file in the same commit.
        done_nights = relabelled_nights(repo)
        report["already_relabelled"] = [{"night": n, "manifest": done_nights[_instant(n)]} for n in asked
                                        if _instant(n) in done_nights]
        report["seed"] = seed(repo, seed_from, state, [n for n in asked if _instant(n) not in done_nights])
        seeded = [e for e in report["seed"]["pairs"] if _triple(e) not in known]
        report["seed"]["new_pairs"] = len(seeded)
        if report["seed"]["stopped"] and apply:
            raise SystemExit(f"not applied: the seed stopped: {report['seed']['stopped']}")
        if keys is None:
            head = _git(seed_from, "rev-parse", "HEAD")
            votes, unreadable = scrape_votes(seed_from, head, state)
            keys = {L._dedupe_key(v) for _, v in votes} - {""}
            report["scrape"] = f"{seed_from} at {head[:12]}"
    clone = None
    if scrape is not None or seed_from is not None:
        clone = seed_from if scrape is None else (scrape.resolve() if (scrape / ".git").exists() else None)
        report["scrape_problems"] = scrape_problems(repo, clone, state, unreadable, scrape is not None and clone is None, files)
        if scrape is not None and clone is None and not (repo / ".windycivi" / "last-processed-sha").exists():
            report["scrape_warnings"] = [PLAIN_NO_MARKER]
    else:
        report["scrape_problems"] = []
    # What each manifest line was checked against: the scrape's commit, and what the data repo last processed.
    marker = repo / ".windycivi" / "last-processed-sha"
    report["checked_against"] = {
        "scrape_head": _git(clone, "rev-parse", "HEAD") if clone is not None else None,
        "last_processed_sha": marker.read_text(encoding="utf-8").strip() if marker.exists() else None}
    if apply and (report["scrape_problems"] or report["renames_unreadable"] or report["returns_unreadable"]):
        bad = report["scrape_problems"] + ([f"{report['renames_unreadable']} line(s) of {RENAMES} don't read"]
                                           if report["renames_unreadable"] else []) + (
            [f"{report['returns_unreadable']} line(s) of {RETURNS} don't read"] if report["returns_unreadable"] else [])
        raise SystemExit("not applied: " + "; ".join(bad))
    noted = known | {_triple(e) for e in seeded}
    report["log_only_not_noted"] = [p for p in from_log if _triple(p) not in noted]
    # Any --apply waits while the log alone finds a likely rename nothing notes, on a night this run's seed didn't
    # replay and no relabel commit has seeded: an edit now marks nights relabelled (and a relabelled night is never
    # seeded), so that night's pairs could stay doubled for good. A pair this run's seed replayed and refuted
    # doesn't count.
    replayed = {_instant(n["night"]) for n in ((report["seed"] or {}).get("nights") or [])} | set(relabelled_nights(repo))
    report["log_only_unseeded"] = [p for p in report["log_only_not_noted"] if _instant(p.get("night")) not in replayed]
    if apply and report["log_only_unseeded"]:
        nights = sorted({p["night"] for p in report["log_only_unseeded"]})
        raise SystemExit(f"not applied (nothing written): the log alone finds {len(report['log_only_unseeded']):,} likely "
                         f"rename(s) that neither {RENAMES} nor this run's seed notes, on night(s) {', '.join(nights)}: "
                         f"seed them in this run (--seed-from, with --night for each) first. An apply marks nights "
                         f"relabelled, and a relabelled night is never seeded, so their pairs would stay doubled.")
    todo = pending(repo, seeded, tuple(rules))
    # An old key that came back after its relabel (the nightly's returns file) is pending again, to relabel into the
    # new key again or for a person to keep (--keep).
    report["returns"] = unsettled_returns(repo, returns_read)
    every_open = open_returns_by(repo, returns_read)  # an earlier "differs" return isn't hidden by a later one
    # Tamara's exception to never-edited logs is one relabel commit per repo: after it, a log edit needs her typed OK.
    report["relabelled_before"] = any(e["action"] == "relabelled" for e in manifest_lines_of(repo))
    again_needed = report["relabelled_before"] and not relabel_again
    for r in report["returns"]:
        todo.setdefault(r["path"], []).append({**r, "rule": "returned", "returned": True})
    report["pending"] = sum(len(v) for v in todo.values())
    report["kept"] = take_kept(todo, wanted, kept_before(repo))
    returned = {bill: [p for p in ps if p.get("returned")] for bill, ps in todo.items()}
    todo = {bill: [p for p in ps if not p.get("returned")] for bill, ps in todo.items()}
    # A kept return keeps the old key as a roll call of its own: its other open returns (the new key was renamed
    # on while one was open) are kept with it.
    for p in [p for p in report["kept"] if p.get("returned")]:
        for q in [q for q in returned.get(p["path"], []) if q["old_key"] == p["old_key"]]:
            report["kept"].append({**q, "reason": p["reason"], "note": f"kept with {p['old_key']} -> {p['new_key']}"})
        returned[p["path"]] = [q for q in returned.get(p["path"], []) if q["old_key"] != p["old_key"]]
    # Each old key is relabelled again into its key now, as the nightly reads the manifests (a chain's last key).
    now_keys = G.read_relabelled(repo / MANIFEST_DIR) if any(returned.values()) else {}
    # A person's decisions: checked before anything is edited; any failure refuses the whole run.
    settled = [e for e in manifest_lines_of(repo) if e["action"] in ("relabelled", "kept")]
    report["decided"], report["already_decided"], by_bill = [], [], {}
    refused = []
    for d in decisions:
        done_in = _already_decided(d, settled)
        if done_in:
            report["already_decided"].append({"path": d["path"], "old_key": d["old_key"], "manifest": done_in})
            continue
        if d["path"] not in all_lines:
            refused.append(f"{d['path']}: no such bill")
            continue
        why = check_decision(d, all_lines[d["path"]][1], settled, todo.get(d["path"], []), keys,
                             tuple(_triple(e) for e in wanted))
        if why:
            refused.append(f"{d['path']} {d['old_key']}: {why}")
        d["kept_before"] = [e["_manifest"] for e in settled if e["action"] == "kept" and e["path"] == d["path"]
                            and e["old_key"] == d["old_key"] and e["new_key"] in d["keep"]]
        d["kept_before_keys"] = sorted({e["new_key"] for e in settled if e["action"] == "kept" and e["path"] == d["path"]
                                        and e["old_key"] == d["old_key"] and e["new_key"] in d["keep"]})
        by_bill.setdefault(d["path"], []).append(d)
    if refused:
        raise SystemExit("--decide refused (nothing written): " + "; ".join(refused))
    for bill, ds in by_bill.items():
        olds = {d["old_key"] for d in ds}
        notes = {(p["old_key"], p["new_key"]): p for p in todo.get(bill, [])}
        for d in ds:
            d["pairs"] = {key: notes.get((d["old_key"], key)) for key in (d["relabel_to"], *d["keep"])}
        todo[bill] = [p for p in todo.get(bill, []) if p["old_key"] not in olds]
    report["declined"] += [{**p, "code": "no_such_bill", "reason": REASONS["no_such_bill"]}
                           for b, ps in todo.items() if b not in all_lines for p in ps]
    # A return left open gets no manifest line: the state auditor shows it as open until one settles it.
    report["returns_declined"] = [{**p, "into": p["new_key"], "code": "no_such_bill", "reason": REASONS["no_such_bill"]}
                                  for b, ps in returned.items() if b not in all_lines for p in ps]
    report["settled_returns"] = []
    edits = []
    for bill, (path, lines) in all_lines.items():
        report["bills"] += 1
        before = len(L.read_votes_of(lines))
        report["votes_before"] += before
        pairs = todo.get(bill, []) + (detect_extra(lines) if extra and seed_from is None else [])
        accepted, declined = check(path, lines, pairs, keys) if pairs else ([], [])
        report["declined"] += [{"path": bill, **p} for p in declined]
        if accepted and again_needed:
            # After the relabel commit a renamed key waits for --relabel-again, as a return does; a --keep goes on.
            report["waiting"] = report.get("waiting", []) + [
                {"path": bill, **p, "code": "waiting_relabel_again", "reason": REASONS["waiting_relabel_again"]}
                for p in accepted]
            accepted = []
        data = None
        ds = by_bill.get(bill, [])
        rs, dropped = [], 0
        groups: dict = {}
        for r in returned.get(bill, []):
            groups.setdefault(r["old_key"], []).append(r)
        for k, open_ in groups.items():
            latest = max(open_, key=lambda r: _instant(r["night"]))
            target = now_keys.get(bill, {}).get(k) or latest["new_key"]
            why = check_return(lines, {"old_key": k, "new_key": target}, keys)
            if why:
                report["returns_declined"] = report.get("returns_declined", []) + [
                    {"path": bill, **r, "into": target, "code": why, "reason": REASONS[why]} for r in open_]
                continue
            key_of = [L._dedupe_key(line.get("vote_event") or {}) for line in lines]
            newest = next(lines[i] for i in reversed(range(len(lines))) if key_of[i] == target)
            last_k = next(lines[i] for i in reversed(range(len(lines))) if key_of[i] == k)
            versions = {L.vote_substance(lines[i].get("vote_event") or {}) for i, x in enumerate(key_of) if x == target}
            every = [x for r in open_ for x in every_open.get((*_triple(r), r.get("after_settle")), [r])]
            why = None
            # Every return since its last settle was identical to the new key's newest on its own night, every line
            # under K is a version of the key's vote, and K's latest line is its newest now. A K line that is no version
            # of it may be another roll call, never merged without a person; every line a version, but the key changed
            # since (or a return was logged against another version), is the same vote, left open as well for now.
            if any(L.vote_substance(lines[i].get("vote_event") or {}) not in versions for i, x in enumerate(key_of) if x == k):
                why = "return_differs"
            elif (any(x.get("vote") != "identical" for x in every)
                    or L.vote_substance(last_k.get("vote_event") or {}) != L.vote_substance(newest.get("vote_event") or {})):
                why = "new_key_changed_since"
            elif any(target in (p["old_key"], p["new_key"]) or k in (p["old_key"], p["new_key"]) for p in accepted):
                why = "new_key_relabelled_now"
            elif not relabel_again:
                why = "waiting_relabel_again"  # left open: a --keep-only run needs no flag
            if why:
                report["returns_declined"] = report.get("returns_declined", []) + [
                    {"path": bill, **r, "into": target, "code": why, "reason": REASONS[why]} for r in open_]
                continue
            target_id = newest.get("id")
            dropped += len({lines[i].get("id") for i, x in enumerate(key_of) if x == k} - {target_id})
            rs.append({"old_key": k, "new_key": target, "open": open_})
        if accepted or ds or rs:
            # Every edit is checked here, in a dry run too, so nothing is written unless all of them will be.
            after, changes = relabelled(lines, accepted) if accepted else (lines, {})
            done = []
            for d in ds:
                after, change = decided(after, d)
                done.append({**d, **change})
            backs = []
            for r in rs:
                after, change = returned_back(after, r)
                backs.append({**r, **change})
            data = _planned(path, lines, after)
            if rs and (data is None or before - len(L.read_votes_of(after)) != len(accepted) + len(ds) + dropped):
                raise SystemExit(f"not applied (nothing written): {bill}: relabelling its returned old key(s) again "
                                 f"doesn't round-trip or doesn't drop readers by one per returned vote")
            for b in backs:
                # Every open return of the old key is settled by the one relabel; its edits are listed once, on the
                # line for the key the lines went to (else the latest return's line).
                lister = next((r for r in b["open"] if r["new_key"] == b["new_key"]),
                              max(b["open"], key=lambda r: _instant(r["night"])))
                for r in b["open"]:
                    mine = r is lister
                    report["settled_returns"].append({
                        "path": bill, **{k: r.get(k) for k in ("old_key", "new_key", "vote", "night")}, "id": b["id"],
                        **({"settles_after": r["after_settle"]} if r.get("after_settle") else {}),
                        "relabelled_lines": b["relabelled_lines"] if mine else [],
                        "reided_lines": b["reided_lines"] if mine else [],
                        **({} if r["new_key"] == b["new_key"] else {
                            "note": f"{r['new_key']} is {b['new_key']} now: the old key's lines went to {b['new_key']}"
                                    + ("" if mine else " (listed on the old key's other line)")})})
            if ds and data is None and accepted:
                # A plain pair that can't be rewritten exactly is declined, and the decisions go on alone.
                alone, done_alone = lines, []
                for d in ds:
                    alone, change = decided(alone, d)
                    done_alone.append({**d, **change})
                data_alone = _planned(path, lines, alone)
                if data_alone is not None:
                    report["declined"] += [{"path": bill, **p, "code": "no_round_trip", "reason": REASONS["no_round_trip"]}
                                           for p in accepted]
                    accepted, changes, after, done, data = [], {}, alone, done_alone, data_alone
            if ds:
                if data is None:
                    raise SystemExit(f"--decide refused (nothing written): {bill}: a line to change doesn't round-trip")
                if before - len(L.read_votes_of(after)) != len(accepted) + len(ds) + dropped:
                    raise SystemExit(f"--decide refused (nothing written): {bill}: readers would read {before} -> "
                                     f"{len(L.read_votes_of(after))} votes, not one fewer per pair and decision")
                shared = shared_ids(after, [key for d in ds for key in (d["relabel_to"], *d["keep"])])
                if shared:
                    raise SystemExit(f"--decide refused (nothing written): {bill}: ids still shared: {', '.join(shared)}")
                day_of = lambda line: str((line.get("vote_event") or {}).get("start_date") or "")[:10]
                for d in done:
                    d_day = next(day_of(l) for l in lines if L._dedupe_key(l.get("vote_event") or {}) == d["relabel_to"])
                    other = [n for n in d["relabelled_lines"] if n not in d["superseded"] and day_of(lines[n - 1]) != d_day]
                    if other:
                        report.setdefault("decision_warnings", []).append(
                            f"{bill} {d['old_key']}: old-key line(s) {other}, not superseded, are votes of another day "
                            f"than {d['relabel_to']}'s ({d_day}): check they are that roll call")
                read = {L._dedupe_key(v): v for v in L.read_votes_of(after)}
                last_id = {L._dedupe_key(l.get("vote_event") or {}): l.get("id") for l in after}
                for d in done:
                    report["decided"].append({**d, "votes_before": before, "votes_after": len(L.read_votes_of(after)),
                                              "current": {key: {"id": last_id.get(key), "counts": read[key].get("counts")}
                                                          if key in read else None for key in (d["relabel_to"], *d["keep"])}})
            elif data is None:
                report["declined"] += [{"path": bill, **p, "code": "no_round_trip", "reason": REASONS["no_round_trip"]}
                                       for p in accepted]
        if data is not None:
            report["accepted"] += [{"path": bill, **p, **changes[n]} for n, p in enumerate(accepted)]
            report["votes_after"] += len(L.read_votes_of(after))
            edits.append((path, data))
        else:
            report["votes_after"] += before
    if keys is None:
        for p in report["accepted"]:
            p["unconfirmed"] = "no --scrape: the old key may still be scraped unchanged"
    # The manifest: each relabelled pair, each pair a person kept, and each declined one but the opt-in extras
    # (those wait on an OK), so the state auditor sees the declined ones as a person's to decide, not as a
    # relabel waiting. A decline already written isn't written again. A dry run writes nothing.
    def first(p: dict[str, Any], action: str) -> dict[str, Any]:
        return {"path": p.get("path"), "old_key": p.get("old_key"), "new_key": p.get("new_key"), "action": action}
    tail = lambda p: {k: p.get(k) for k in ("rule", "vote", "night")}
    written = declined_before(repo)
    report["manifest_lines"] = (
        [{**first(p, "relabelled"), "settles_return": True,
          **({"settles_after": p["settles_after"]} if p.get("settles_after") else {}),
          **({"note": p["note"]} if p.get("note") else {}),
          "rule": "returned", **{k: p.get(k) for k in ("id", "vote", "night", "relabelled_lines", "reided_lines")}}
         for p in report["settled_returns"]]
        + [{**first(p, "relabelled"), **({"note": p["decided"]} if p.get("decided") else {}),
          **{k: p.get(k) for k in ("id", "rule", "vote", "night", "relabelled_lines", "reided_lines")}} for p in report["accepted"]]
        + [{**first(p, "kept"), "reason": p["reason"], **({"note": p["note"]} if p.get("note") else {}), **tail(p),
            **({"settles_return": True} if p.get("returned") else {}),
            **({"settles_after": p["after_settle"]} if p.get("returned") and p.get("after_settle") else {})}
           for p in report["kept"]]
        + [{**first(p, "declined"), "reason": p["code"],
            "note": p["reason"] + (f" (a person kept the other candidate(s) ({', '.join(p['others'])}); this one "
                                   f"stays unrelabelled)" if p.get("decided") else ""), **tail(p)}
           for p in report["declined"] if p["code"] != "extra_rule" and written.get(_triple(p)) != p["code"]]
        + [line for d in report["decided"] for line in _decision_lines(d, all_lines[d["path"]][1])])
    declined_lines = sum(1 for line in report["manifest_lines"] if line["action"] == "declined")
    report["applied"] = apply
    # One manifest per repo per UTC day, so the manifests' names (the date, then the commit before) sort by time,
    # for this tool and for the state auditor, which both read a pair's latest decline by name.
    today = manifest_name("0000000", now)[:10]
    same_day = sorted(m.name for m in (repo / MANIFEST_DIR).glob(f"{today}-vote-keys-*.jsonl") if MANIFEST_NAME.match(m.name))
    report["same_day_manifest"] = same_day[0] if same_day and report["manifest_lines"] else None
    # Tamara's exception to never-edited logs is one relabel commit per repo. Another commit that edits a log here
    # (a --decide after the relabel) needs her own typed OK for this repo. Returns and renamed keys never reach here
    # without it: they wait ("waiting_relabel_again").
    if apply and edits and again_needed:
        raise SystemExit(AGAIN_GATE)
    if apply and report["same_day_manifest"]:
        raise SystemExit(f"not applied: {MANIFEST_DIR / same_day[0]} was written today (UTC). One manifest per day keeps "
                         f"their names in time order for the state auditor: run again after 00:00 UTC.")
    if apply and (report["manifest_lines"] or seeded):
        head = _git(repo, "rev-parse", "HEAD")
        for path, data in edits:
            _write(path, data)
        to_add = seeded  # the opt-in rules' pairs too: the auditor shows them waiting on an OK
        if to_add:
            _append_renames(repo, to_add)
        paths = [str(p.relative_to(repo)) for p, _ in edits] + ([str(RENAMES)] if to_add else [])
        manifest = None
        if report["manifest_lines"]:
            manifest = repo / MANIFEST_DIR / manifest_name(head, now)
            manifest.parent.mkdir(parents=True, exist_ok=True)
            manifest.write_text("".join(L.dumps({**line, "commit_before": head, **report["checked_against"]}) + "\n"
                                        for line in report["manifest_lines"]), encoding="utf-8")
            paths.insert(0, str(manifest.relative_to(repo)))
        _git(repo, "add", "--", *paths)
        n, k = len(report["accepted"]), sum(1 for line in report["manifest_lines"] if line["action"] == "kept")
        m = len(report["decided"])
        s = len({(p["path"], p["old_key"]) for p in report["settled_returns"]})
        again = f"Relabel {s:,} returned old vote key(s) again" if s else ""
        seeded_note = (f" {len(to_add)} pair(s) seeded from the rename night's own scrape were added to {RENAMES}"
                       f" (\"source\": \"seed\")." if to_add else "")
        listed = (f" The old keys, the lines changed, the kept pairs and the declined ones with their reasons are in "
                  f"{manifest.relative_to(repo)}." if manifest else "")
        extras = ([f"{k:,} kept as their own roll calls by a person"] if k else []) + (
            [f"{declined_lines:,} declined for a person"] if declined_lines else [])
        subject = ((again + (f" and record vote-key decisions" if n or m or k else "")) + (f" ({'; '.join(extras)})" if extras else "")
                   if s and manifest else
                   (f"Relabel {n:,} renamed vote key(s)" + (f" and {m:,} old key(s) a person decided" if m else "") + ", one time"
                    if n else f"Relabel {m:,} old key(s) a person decided, one time" if m
                    else "Record vote-key decisions, one time (nothing relabelled)")
                   + (f" ({'; '.join(extras)})" if extras else "") if manifest else
                   f"Note {len(to_add):,} renamed vote key pair(s) from the seed; none relabelled")
        _git(repo, "commit", "-q", "-m",
             f"{subject}\n\n"
             + ("Each renamed vote now reads once, under its old id and the scraper's current key." if manifest else
                "Their rules are opt-in: they wait on an OK.")
             + f"{listed}{seeded_note} Made by actions/format/relabel_vote_keys.py on {head[:12]}.")
        report["commit"] = _git(repo, "rev-parse", "HEAD")
        report["manifest"] = str(manifest.relative_to(repo)) if manifest else None
    return report


AGAIN_GATE = ("not applied (nothing written): this repo already has a relabel commit (a manifest with a relabelled "
              "line), and this run would edit its vote logs again. The exception to never-edited logs is one "
              "commit per repo: a second one needs Tamara's own typed OK for this repo, then --relabel-again. "
              "Keeping a returned key (--keep) writes only a manifest line and needs no flag.")


def _night_of(lines: list[dict[str, Any]], key: str) -> Optional[str]:
    first = next((l.get("first_seen") for l in lines if L._dedupe_key(l.get("vote_event") or {}) == key), None)
    when = _instant(first)
    return when.strftime("%Y-%m-%dT%H:%M:%SZ") if when else None


def _decision_lines(d: dict[str, Any], lines: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """A decision's manifest lines: one relabelled (K, D), marked as a person's, with the superseded lines as a
    field (never an action: the auditor reads any other action as unreadable), and one kept (K, D2) per kept key."""
    def noted(key: str) -> dict[str, Any]:
        # rule and vote only when the renames file notes the pair (a kept second roll call usually isn't);
        # night always: the pair's night, else the key's first line's.
        p = d["pairs"].get(key) or {}
        return {**{k: p[k] for k in ("rule", "vote") if p.get(k)}, "night": p.get("night") or _night_of(lines, key)}
    base = lambda key, action: {"path": d["path"], "old_key": d["old_key"], "new_key": key, "action": action}
    out = [{**base(d["relabel_to"], "relabelled"), **({"note": d["note"]} if d["note"] else {}), "decided_by": "person",
            "superseded_lines": d["superseded"], "superseded_reason": d["reason"],
            **({"checked": d["checked"]} if d["checked"] else {}), "id": d["id"], **noted(d["relabel_to"]),
            "relabelled_lines": d["relabelled_lines"], "reided_lines": d["reided_lines"]}]
    for key in d["keep"]:
        k = d["kept"][key]
        if key in d.get("kept_before_keys", []) and not k["reided_lines"]:
            continue  # kept earlier (--keep), and its id stays: that line still holds
        note = "; ".join(x for x in (d["note"], "no lines under this key now" if k.get("no_lines") else "") if x)
        out.append({**base(key, "kept"), "reason": KEEP_REASON, **({"note": note} if note else {}),
                    "decided_by": "person", "id": k["id"], **noted(key), "reided_lines": k["reided_lines"]})
    return out


def _kept_text(lines: list[dict[str, Any]]) -> str:
    by_keep = sum(l["action"] == "kept" and not l.get("decided_by") for l in lines)
    by_decision = sum(l["action"] == "kept" and bool(l.get("decided_by")) for l in lines)
    if by_decision and by_keep:
        return f"{by_keep + by_decision:,} kept ({by_keep:,} a person's --keep, {by_decision:,} a person's decision)"
    return f"{by_decision:,} kept (a person's decision)" if by_decision else f"{by_keep:,} kept (a person's --keep)"


def summary(report: dict[str, Any]) -> str:
    acc, dec = report["accepted"], report["declined"]
    where = f"{RENAMES} and the seed" if report.get("seed") else str(RENAMES)
    out = [f"{report['repo']}: {report['bills']:,} bills with vote logs; {report['pending']:,} pending pair(s) in "
           f"{where}; scrape: {report['scrape'] or 'none (dry run only)'}"]
    kinds = lambda ps, why: sorted(Counter(p["rule"] + ", " + p["vote"] + (": " + p["reason"] if why else "") for p in ps).items())
    out.append(f"  to relabel: {len(acc):,}" + "".join(f"\n    {k}: {v:,}" for k, v in kinds(acc, False)))
    out.append(f"  declined: {len(dec):,}" + "".join(f"\n    {k}: {v:,}" for k, v in kinds(dec, True)))
    out.append(f"  readers (read_votes): {report['votes_before']:,} votes before, {report['votes_after']:,} after")
    for n in report.get("already_relabelled") or []:
        out.append(f"  seed: {n['night']} is already relabelled (manifest {n['manifest']}); not seeded")
    if report.get("seed_warning"):
        out.append(f"  WARNING: seed: {report['seed_warning']}")
    for w in report.get("decision_warnings") or []:
        out.append(f"  WARNING: decision: {w}")
    sd = report.get("seed")
    if sd:
        for n in sd["nights"]:
            out.append(f"  seed {n['night']} from {n['scrape_commit'][:12]}: {n['votes_in_scrape']:,} votes in the scrape, "
                       f"{n['bills_replayed']:,} bills replayed, {n['lines_reproduced']:,} logged lines reproduced byte for byte "
                       f"({n['bills_in_another_file_order']:,} bill(s) in another file order; by the writer's id rule: "
                       + (", ".join(f"{k} {v:,}" for k, v in n.get("bills_by_id_rule", {}).items()) or "none") + "), "
                       f"{len(n['differences'])} bill(s) differ, {n['pairs']:,} pair(s)")
        out.append(f"  seed: {'STOPPED: ' + sd['stopped'] if sd['stopped'] else 'ok'}; {sd.get('new_pairs', 0):,} new pair(s)")
    left = report.get("log_only_not_noted") or []
    out.append(f"  found by the log-only replay but not noted (cross-check): {len(left):,}"
               + "".join(f"\n    {k}: {v:,}" for k, v in sorted(Counter(p["rule"] + ", " + p["vote"] for p in left).items())))
    for r in report.get("settled_returns") or []:
        out.append(f"  return relabelled again: {r['path'].rsplit('/', 1)[-1]} {r['old_key']} -> {r['new_key']} "
                   f"(lines {r['relabelled_lines']}, under {r['id']}; returned {r['night']})")
    for p in report.get("waiting") or []:
        out.append(f"  renamed key waiting: {p['path'].rsplit('/', 1)[-1]} {p['old_key']} -> {p['new_key']}: {p['reason']}")
    for r in report.get("returns_declined") or []:
        out.append(f"  return left open: {r['path'].rsplit('/', 1)[-1]} {r['old_key']} -> {r['new_key']} (into "
                   f"{r['into']}): {r['reason']}")
    if report.get("returns"):
        settled = {_triple(s) for s in report.get("settled_returns") or []}
        kept = {_triple(k) for k in report.get("kept") or [] if k.get("returned")}
        out.append(f"  returns: {len(report['returns']):,} unsettled; {len(settled):,} relabelled again, {len(kept):,} "
                   f"kept, {len(report['returns']) - len(settled) - len(kept):,} left open")
    if report.get("returns_unreadable"):
        out.append(f"  {RETURNS}: {report['returns_unreadable']:,} line(s) don't read (--apply refuses)")
    if report.get("renames_unreadable"):
        out.append(f"  {RENAMES}: {report['renames_unreadable']:,} line(s) don't read (--apply refuses)")
    for why in report.get("scrape_problems") or []:
        out.append(f"  scrape: {why} (--apply refuses)")
    for why in report.get("scrape_warnings") or []:
        out.append(f"  {why}")
    for d in report.get("decided") or []:
        cur = d["current"][d["relabel_to"]] or {}
        out.append(f"  decided: {d['path'].rsplit('/', 1)[-1]} {d['old_key']} -> {d['relabel_to']} (lines "
                   f"{d['relabelled_lines']} relabelled, superseded {d['superseded']}), kept {', '.join(d['keep']) or 'none'}; "
                   f"now current: {cur.get('id')}; new ids for kept keys: "
                   + (", ".join(f"{k} {v['id']}" for k, v in d["kept"].items() if v["reided_lines"]) or "none"))
    for d in report.get("already_decided") or []:
        out.append(f"  decided already: {d['path'].rsplit('/', 1)[-1]} {d['old_key']} ({d['manifest']}); nothing to do")
    lines = report.get("manifest_lines") or []
    waits = len(report.get("waiting") or []), sum(r.get("code") == "waiting_relabel_again" for r in report.get("returns_declined") or [])
    if any(waits) and lines and not report.get("commit"):
        out.append(f"  {waits[0]:,} renamed key(s) and {waits[1]:,} return(s) wait for --relabel-again: an --apply now "
                   f"commits today's manifest without them, and a run with the flag then waits until 00:00 UTC")
    out.append(f"  manifest: {sum(l['action'] == 'relabelled' for l in lines):,} relabelled, "
               f"{_kept_text(lines)}, "
               f"{sum(l['action'] == 'declined' for l in lines):,} declined (for a person; opt-in extras and "
               f"declines already written left out)"
               + ("" if report.get("commit") else " (nothing to write)" if report.get("applied") else " (dry run: not written)"))
    if report.get("same_day_manifest") and not report.get("commit"):
        out.append(f"  {report['same_day_manifest']} was written today (UTC): --apply refuses until 00:00 UTC")
    if report.get("commit"):
        out.append(f"  committed {report['commit'][:12]} (not pushed); manifest {report['manifest'] or 'none (only seeded pairs)'}")
    return "\n".join(out)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("repo", type=Path, help="a formatted data repo checkout")
    ap.add_argument("--scrape", type=Path, help="the current raw scrape: a scraper checkout (its _data/<state>/ is read, not below) or a folder of vote_event_*.json files")
    ap.add_argument("--show-extra", action="store_true", help="also list nc_roll_call_number and motion_classification_only pairs (never applied). "
                    "With --seed-from, name their night with --night (NC's: 2026-11-28T16:32:02Z): the log-only replay that picks the nights "
                    "finds only the applied rules' pairs")
    ap.add_argument("--report", type=Path, help="write every pair, accepted and declined, to this JSON file")
    ap.add_argument("--apply", action="store_true", help="relabel and commit (not push)")
    ap.add_argument("--seed-from", type=Path, help="a clone of the scraper repo (blobless is fine): seed rename nights from their own scrape")
    ap.add_argument("--night", action="append", help="a night to seed (first_seen); default: the nights the log-only replay finds")
    ap.add_argument("--auditor-ready", action="store_true",
                    help=f"the gate: every --apply refuses without it. Give it only once {GATE_PRS} have all merged")
    ap.add_argument("--rules", default="", help="opt-in rules to relabel too, comma-separated (nc_roll_call_number, "
                    "motion_classification_only): only on an OK after checking them at the source")
    ap.add_argument("--keep", type=Path, help="a person's pairs that are not renames (JSONL of path, old_key, new_key; "
                    "optional reason and note): written as \"kept\"; keeping all but one candidate of an ambiguous group decides it")
    ap.add_argument("--relabel-again", action="store_true",
                    help="allow a second log-editing relabel commit on a repo that already has one (settling returned "
                         "old keys that are the same vote, a renamed key noted after it, or a --decide after the relabel): only on Tamara's own typed OK for that repo")
    ap.add_argument("--decide", type=Path, help="a person's decisions for an old key that named more than one roll call "
                    "(JSONL of path, old_key, relabel_to, keep, superseded, reason, note, checked)")
    args = ap.parse_args()
    report = run(args.repo, args.scrape, args.show_extra, args.apply, args.seed_from, args.night, args.auditor_ready,
                 args.keep, tuple(r for r in args.rules.split(",") if r), decide=args.decide,
                 relabel_again=args.relabel_again)
    print(summary(report))
    if args.report:
        args.report.write_text(json.dumps(report, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
