#!/usr/bin/env python3
"""
One-time relabel of renamed vote keys in a formatted data repo.

    python3 relabel_vote_keys.py <data repo> [--scrape <folder> | --seed-from <scraper clone> [--night <first_seen>]...]
                                 [--show-extra] [--report <file.json>] [--apply]

When a scraper renames its vote keys within one form (NJ added the vote's day, 2026-12; PR added "-000N",
2026-12-29), the nightly writer logs each vote again under the new key, as main always has, and notes a likely
rename (utils/log_jsonl.py, _likely_rename). Readers then read each of those votes twice. This script fixes a
repo's log once, in one new commit:

- every line under the old key K gets the new key N as its `vote_event.dedupe_key`, and nothing else changes;
- every line under N gets the old vote's id I (picked by key, not id: another vote can share N's "~hash" id);
- lines stay in file order, so the vote's newest scrape is still its current version.

Readers then read one vote, and later nights' scrapes, which send N, match their own lines by the writer's normal
rule. Appending can't do this: two different keys of one form are two votes to every reader, even under one id.
Each pair is listed in a manifest, `.windycivi/relabels/<UTC date>-vote-keys-<first 7 of the commit before>.jsonl`
(the state auditor reads only that name pattern, MANIFEST_NAME), with the old key, the lines changed and the
commit before; git keeps every old byte.

Which pairs: the pending ones in `.windycivi/vote_key_renames.jsonl`, which the nightly writer fills with each
likely rename it saw with the whole night's scrape in view (utils/bill_guards.py; rules "added_day" and
"added_part"). A pair is pending until a manifest in `.windycivi/relabels/` lists its (path, old_key, new_key).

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
  same single commit as the relabel and the manifest. A dry run writes nothing.
The nights to seed are the ones a replay of the log alone finds renames on (or --night). That log-only replay
is also a cross-check: any pair it finds that neither the file nor the seed notes is listed. A blobless clone
of the scraper repo is enough: the night's vote blobs are fetched in one request. With --seed-from and no
--scrape, the current scrape is the clone's newest commit.

Each pair is re-checked against the whole log and the current raw scrape, and declined, with its reason, when:
- it is "ambiguous" (two or more new keys could be the one old vote): a person decides;
- the old key is still in the current scrape, or the new key isn't;
- the new key's first line isn't of the pair's night (compared as times; new_id is only a hint);
- the old key has lines after the new key's first line (it came back: two roll calls);
- the old key's lines are under more than one id, not the ids noted, or the old id also holds another key;
- another pending pair of the bill has the same old or new key (twins), or the pair is part of a chain;
- the bill's readers' count (read_votes) wouldn't drop by exactly one per pair.

--show-extra also lists two kinds the nightly rules don't catch, never applied by this version; they are for
checking against the live sites first. With --seed-from they are found with the whole scrape in view, else by a
log replay:
- "nc_roll_call_number": NC's `[S]-401` became `.../RollCallVoteTranscript/2025/S/401` in the scrape that also
  fixed its 12-hour clock (02:38 -> 14:38), so the writer's fallback (identifier, day, motion and time) missed;
- "motion_classification_only": an "added_part" pair whose vote differs only in `motion_classification` (PR's
  217, `["passage"]` -> `[]`).

The default is a dry run: nothing is written. --apply writes the files, the seeded lines and the manifest and
makes one commit, not pushed. It refuses unless the checkout is clean, on main, and equal to origin's main at that
moment (read with ls-remote), unless the current scrape is known (--scrape or --seed-from), and if the seed
stopped. To publish: fetch again, check that origin/main is still the commit before, and push without force. If a
nightly landed in between, reset to origin/main and run this again.
"""
from __future__ import annotations

import argparse
import itertools
import json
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


def done_triples(repo: Path) -> set:
    done = set()
    for manifest in sorted((repo / MANIFEST_DIR).glob("*.jsonl")):
        if MANIFEST_NAME.match(manifest.name):
            done |= {_triple(e) for e in L.read_lines(manifest)}
    return done


def pending(repo: Path, extra_lines: Optional[list[dict[str, Any]]] = None) -> dict[str, list[dict[str, Any]]]:
    """The renames file's pairs (plus `extra_lines`, the seed's) that no manifest lists yet, by bill path."""
    done = done_triples(repo)
    out: dict[str, list[dict[str, Any]]] = {}
    for e in renames_file(repo) + list(extra_lines or []):
        if _triple(e) not in done:
            out.setdefault(e.get("path"), []).append({**e, "extra": bool(e.get("extra"))})
    return out


def _triple(e: dict[str, Any]) -> tuple:
    return (e.get("path"), e.get("old_key"), e.get("new_key"))


def renames_file(repo: Path) -> list[dict[str, Any]]:
    """The renames file's lines that read (the writer skips the others the same way)."""
    try:
        text = (repo / RENAMES).read_text(encoding="utf-8")
    except FileNotFoundError:
        return []
    out = []
    for raw in text.splitlines():
        try:
            e = json.loads(raw)
        except ValueError:
            continue
        if isinstance(e, dict):
            out.append(e)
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


def seed_night(repo: Path, state: str, night: str, sha: str, votes: list[tuple[str, dict]], extra: bool = False
               ) -> dict[str, Any]:
    """Replay one night's scrape through the nightly's own select_new_votes, filed into bills as format's
    file_votes files them, and check it reproduces that night's logged lines byte for byte. Returns the
    report: "pairs" (renames-file lines, marked "source": "seed" and the scrape commit), "differences"
    (none, or the pairs aren't to be trusted) and counts."""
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

        def replay(order: list[dict]) -> tuple[list[bytes], list[dict[str, Any]], list[dict[str, Any]]]:
            tonight = [L.vote_event_line(json.loads(json.dumps(d)), stamp) for d in order]
            found: list[dict[str, Any]] = []
            added = L.order_batch(L.select_new_votes(existing, {l.get("id") for l in existing}, tonight, state,
                                                     findings=found), "vote_event")
            return [L.dumps(line).encode("utf-8") for line in added], found, tonight

        bill = "/".join(bill_dir.relative_to(repo).parts)
        replayed.add(bill)
        got, found, tonight = replay(datas)
        if got != raw[start:end] and len(datas) <= MAX_REORDER:
            # The nightly read the scrape in os.listdir order (the runner disk's hash order, not recorded), and
            # which of two new votes gets the plain id and which "~hash" follows it. Another order of this
            # bill's votes that gives the logged bytes exactly is that night's.
            for order in itertools.permutations(datas):
                tried = replay(list(order))
                if tried[0] == raw[start:end]:
                    got, found, tonight = tried
                    reordered += 1
                    break
        if got != raw[start:end]:
            differences.append({"path": bill, "logged": end - start, "replayed": len(got),
                                "first_difference": next((i for i, (a, b) in enumerate(zip(got, raw[start:end])) if a != b),
                                                         min(len(got), end - start))})
        else:
            reproduced += len(got)
        for f in found:
            f.setdefault("path", bill)
        findings += found
        if extra:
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
        if f.get("extra"):
            e["extra"] = True
        pairs.append(e)
    return {"night": G._utc(night), "scrape_commit": sha, "votes_in_scrape": len(votes), "votes_skipped": skipped,
            "bills_replayed": len(replayed), "lines_reproduced": reproduced, "bills_in_another_file_order": reordered,
            "differences": differences,
            "pairs": pairs}


def _seed_extra(existing: list[dict[str, Any]], tonight: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The opt-in extra kinds (_EXTRA) with the whole scrape in view: for a vote that matches nothing logged and
    isn't a likely rename. Listed, never applied."""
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
                            "new_key": key, "new_keys": [key], "rule": rule,
                            "vote": "identical" if same else "differs", "first_seen": line.get("first_seen"),
                            "extra": True})
                break
    return out


def seed(repo: Path, scraper: Path, state: str, nights: list[str], extra: bool = False) -> dict[str, Any]:
    """Seed the given nights, oldest first. Stops for the repo (no pairs) at the first night with no single
    scraper commit, or whose replay doesn't reproduce the log byte for byte."""
    report: dict[str, Any] = {"scraper": str(scraper), "nights": [], "stopped": None, "pairs": []}
    for night in sorted(set(nights), key=lambda n: _instant(n) or datetime.min.replace(tzinfo=timezone.utc)):
        sha, why = night_commit(scraper, state, night)
        if sha is None:
            report["stopped"] = why
            break
        votes, unreadable = scrape_votes(scraper, sha, state)
        one = seed_night(repo, state, night, sha, votes, extra)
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
        if pair["extra"]:
            reason = "extra rule: listed only, not applied in this version"
        elif pair.get("vote") == "ambiguous":
            reason = "ambiguous: two or more new keys could be the old vote; a person decides"
        elif old_keys[k] > 1 or new_keys[n] > 1:
            reason = "twins: another pair has the same old or new key"
        elif k in new_keys or n in old_keys:
            reason = "chain: the key was renamed again"
        elif not k_at or not n_at:
            reason = "a key is missing from the log"
        elif _instant(n_first) != _instant(pair.get("night")):
            reason = "the new key's first line isn't of the noted night"
        elif max(k_at) > min(n_at):
            reason = "the old key came back after the rename (two roll calls)"
        elif len(ids) != 1:
            reason = "the old key's lines are under more than one id"
        elif pair.get("old_ids") is not None and set(pair["old_ids"]) != ids:
            reason = "the old key's id isn't the one noted"
        elif any(line.get("id") in ids and key_of[i] not in (k, n) for i, line in enumerate(lines)):
            reason = "the old id also holds another key"
        elif scrape_keys is not None and k in scrape_keys:
            reason = "the old key is still in the current scrape"
        elif scrape_keys is not None and n not in scrape_keys:
            reason = "the new key isn't in the current scrape"
        if reason:
            declined.append({**pair, "reason": reason})
        else:
            accepted.append({**pair, "id": next(iter(ids))})
    if accepted:
        after, _ = relabelled(lines, accepted)
        before_n, after_n = len(L.read_votes_of(lines)), len(L.read_votes_of(after))
        if before_n - after_n != len(accepted):
            declined += [{**p, "reason": f"readers would read {before_n} -> {after_n} votes, not one fewer per pair"}
                         for p in accepted]
            accepted = []
    return accepted, declined


def scrape_keys_of(folder: Path) -> set:
    keys = set()
    for f in folder.rglob("vote_event_*.json"):
        try:
            key = L._dedupe_key(json.loads(f.read_text(encoding="utf-8")))
        except (ValueError, OSError):
            continue
        if key:
            keys.add(key)
    return keys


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


def _rewrite(path: Path, lines: list[dict[str, Any]], after: list[dict[str, Any]]) -> None:
    """Write `after` over `path`, changing only the lines that differ; every other line keeps its bytes."""
    raw = [r for r in path.read_bytes().split(b"\n") if r.strip()]
    assert len(raw) == len(lines)
    for i, (a, b) in enumerate(zip(lines, after)):
        if a != b:
            if L.dumps(a).encode("utf-8") != raw[i]:
                raise ValueError(f"{path}: line {i + 1} doesn't round-trip through the writer's serializer")
            raw[i] = L.dumps(b).encode("utf-8")
    path.write_bytes(b"".join(r + b"\n" for r in raw))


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


def run(repo: Path, scrape: Optional[Path], extra: bool = False, apply: bool = False,
        seed_from: Optional[Path] = None, nights: Optional[list[str]] = None) -> dict[str, Any]:
    repo = repo.resolve()
    state = repo_state(repo)
    if apply:
        if extra:
            raise SystemExit("--apply never applies the extra rules: run it without --show-extra")
        if scrape is None and seed_from is None:
            raise SystemExit("--apply needs --scrape (or --seed-from): the log alone can't tell an old key that is gone from one still scraped unchanged")
        why = _ready_to_apply(repo)
        if why:
            raise SystemExit(f"not applied: {why}")
    report: dict[str, Any] = {"repo": str(repo), "state": state, "scrape": str(scrape) if scrape else None, "bills": 0,
                              "votes_before": 0, "votes_after": 0, "accepted": [], "declined": [], "seed": None,
                              "log_only_not_noted": []}
    logs = bill_logs(repo)
    all_lines = {"/".join(path.parent.relative_to(repo).parts): (path, L.read_lines(path)) for path in logs}
    # The cross-check: what the nightly rules find in the log alone.
    from_log = [{**p, "path": b} for b, (_, lines) in all_lines.items() for p in log_pairs(lines)]
    known = {_triple(e) for e in renames_file(repo)} | done_triples(repo)
    seeded: list[dict[str, Any]] = []
    keys = scrape_keys_of(scrape) if scrape is not None else None
    if seed_from is not None:
        seed_from = seed_from.resolve()
        if state is None:
            raise SystemExit("--seed-from: the repo must hold exactly one state")
        todo_nights = nights or sorted({p["night"] for p in from_log if _triple(p) not in known})
        report["seed"] = seed(repo, seed_from, state, todo_nights, extra)
        seeded = [e for e in report["seed"]["pairs"] if _triple(e) not in known]
        report["seed"]["new_pairs"] = len(seeded)
        if report["seed"]["stopped"] and apply:
            raise SystemExit(f"not applied: the seed stopped: {report['seed']['stopped']}")
        if keys is None:
            head = _git(seed_from, "rev-parse", "HEAD")
            votes, _ = scrape_votes(seed_from, head, state)
            keys = {L._dedupe_key(v) for _, v in votes} - {""}
            report["scrape"] = f"{seed_from} at {head[:12]}"
    noted = known | {_triple(e) for e in seeded}
    report["log_only_not_noted"] = [p for p in from_log if _triple(p) not in noted]
    todo = pending(repo, seeded)
    report["pending"] = sum(len(v) for v in todo.values())
    report["declined"] += [{**p, "reason": "no such bill in the repo"} for b, ps in todo.items() if b not in all_lines for p in ps]
    edits = []
    for bill, (path, lines) in all_lines.items():
        report["bills"] += 1
        before = len(L.read_votes_of(lines))
        report["votes_before"] += before
        pairs = todo.get(bill, []) + (detect_extra(lines) if extra and seed_from is None else [])
        accepted, declined = check(path, lines, pairs, keys) if pairs else ([], [])
        report["declined"] += [{"path": bill, **p} for p in declined]
        if accepted:
            after, changes = relabelled(lines, accepted)
            report["accepted"] += [{"path": bill, **p, **changes[n]} for n, p in enumerate(accepted)]
            report["votes_after"] += len(L.read_votes_of(after))
            edits.append((path, lines, after))
        else:
            report["votes_after"] += before
    if keys is None:
        for p in report["accepted"]:
            p["unconfirmed"] = "no --scrape: the old key may still be scraped unchanged"
    if apply and report["accepted"]:
        head = _git(repo, "rev-parse", "HEAD")
        for path, lines, after in edits:
            _rewrite(path, lines, after)
        to_add = [e for e in seeded if not e.get("extra")]
        if to_add:
            _append_renames(repo, [{k: v for k, v in e.items() if k != "extra"} for e in to_add])
        manifest = repo / MANIFEST_DIR / manifest_name(head)
        manifest.parent.mkdir(parents=True, exist_ok=True)
        keep = ("path", "old_key", "new_key", "id", "rule", "vote", "night", "relabelled_lines", "reided_lines")
        manifest.write_text("".join(L.dumps({**{k: p.get(k) for k in keep}, "commit_before": head}) + "\n"
                                    for p in report["accepted"]), encoding="utf-8")
        paths = [str(manifest.relative_to(repo)), *[str(p.relative_to(repo)) for p, _, _ in edits]]
        if to_add:
            paths.append(str(RENAMES))
        _git(repo, "add", "--", *paths)
        n = len(report["accepted"])
        seeded_note = (f" {len(to_add)} pair(s) seeded from the rename night's own scrape were added to {RENAMES}"
                       f" (\"source\": \"seed\")." if to_add else "")
        _git(repo, "commit", "-q", "-m",
             f"Relabel {n} renamed vote key(s), one time\n\n"
             f"Each renamed vote now reads once, under its old id and the scraper's current key. The old keys and "
             f"the lines changed are in {manifest.relative_to(repo)}.{seeded_note} Made by "
             f"actions/format/relabel_vote_keys.py on {head[:12]}.")
        report["commit"] = _git(repo, "rev-parse", "HEAD")
        report["manifest"] = str(manifest.relative_to(repo))
    return report


def summary(report: dict[str, Any]) -> str:
    acc, dec = report["accepted"], report["declined"]
    where = f"{RENAMES} and the seed" if report.get("seed") else str(RENAMES)
    out = [f"{report['repo']}: {report['bills']:,} bills with vote logs; {report['pending']:,} pending pair(s) in "
           f"{where}; scrape: {report['scrape'] or 'none (dry run only)'}"]
    kinds = lambda ps, why: sorted(Counter(p["rule"] + ", " + p["vote"] + (": " + p["reason"] if why else "") for p in ps).items())
    out.append(f"  to relabel: {len(acc):,}" + "".join(f"\n    {k}: {v:,}" for k, v in kinds(acc, False)))
    out.append(f"  declined: {len(dec):,}" + "".join(f"\n    {k}: {v:,}" for k, v in kinds(dec, True)))
    out.append(f"  readers (read_votes): {report['votes_before']:,} votes before, {report['votes_after']:,} after")
    sd = report.get("seed")
    if sd:
        for n in sd["nights"]:
            out.append(f"  seed {n['night']} from {n['scrape_commit'][:12]}: {n['votes_in_scrape']:,} votes in the scrape, "
                       f"{n['bills_replayed']:,} bills replayed, {n['lines_reproduced']:,} logged lines reproduced byte for byte "
                       f"({n['bills_in_another_file_order']:,} bill(s) in another file order), "
                       f"{len(n['differences'])} bill(s) differ, {n['pairs']:,} pair(s)")
        out.append(f"  seed: {'STOPPED: ' + sd['stopped'] if sd['stopped'] else 'ok'}; {sd.get('new_pairs', 0):,} new pair(s)")
    left = report.get("log_only_not_noted") or []
    out.append(f"  found by the log-only replay but not noted (cross-check): {len(left):,}"
               + "".join(f"\n    {k}: {v:,}" for k, v in sorted(Counter(p["rule"] + ", " + p["vote"] for p in left).items())))
    if report.get("commit"):
        out.append(f"  committed {report['commit'][:12]} (not pushed); manifest {report['manifest']}")
    return "\n".join(out)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0], formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("repo", type=Path, help="a formatted data repo checkout")
    ap.add_argument("--scrape", type=Path, help="the current raw scrape: a folder of the scraper's vote_event_*.json files")
    ap.add_argument("--show-extra", action="store_true", help="also list nc_roll_call_number and motion_classification_only pairs (never applied)")
    ap.add_argument("--report", type=Path, help="write every pair, accepted and declined, to this JSON file")
    ap.add_argument("--apply", action="store_true", help="relabel and commit (not push)")
    ap.add_argument("--seed-from", type=Path, help="a clone of the scraper repo (blobless is fine): seed rename nights from their own scrape")
    ap.add_argument("--night", action="append", help="a night to seed (first_seen); default: the nights the log-only replay finds")
    args = ap.parse_args()
    report = run(args.repo, args.scrape, args.show_extra, args.apply, args.seed_from, args.night)
    print(summary(report))
    if args.report:
        args.report.write_text(json.dumps(report, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
