"""
Post-processor to clean up placeholder.json files after processing.

When a vote_event or event comes through before its bill, we create a placeholder.json
to hold the folder structure. Once the bill is processed (metadata.json exists), we can
safely delete the placeholder.

When the bill arrives under a spelling that differs only in case or spaces (votes
for "SJRes 999" on one night, bill "SJRES 999" on a later one), the placeholder
folder is folded into the bill: see fold_into_bill.

Either way the votes from earlier nights become the bill's. Votes often come before
their bill, but a vote can also belong to another bill with the same number (IA's
votes scraper once filed 2026 journal votes under 2027-2028). Such votes are set
aside, not passed on: see utils/set_aside.py.

This module also reports "orphaned" placeholders - bills that never got real data,
with persistent tracking to show how long they've been orphaned.
"""

import json
import os
import shutil
from pathlib import Path
from datetime import datetime
from typing import Dict, List, Optional
from utils.log_jsonl import (
    VOTE_EVENT_LOG_FILE,
    _append,
    _find_vote,
    _unique_id,
    dumps,
    read_lines,
    vote_keys,
    vote_substance,
)
from utils import set_aside as A
from utils.path_utils import BillFolders


def load_orphan_tracking(repo_root: Path) -> Dict:
    """
    Load existing orphan tracking data.

    Returns a dict mapping bill_id to tracking info:
    {
      "HR999": {
        "first_seen": "2025-10-21T12:00:00Z",
        "last_seen": "2025-10-23T12:00:00Z",
        "occurrence_count": 3,
        "session": "119",
        "vote_count": 2,
        "event_count": 0
      }
    }
    """
    tracking_file = (
        repo_root / ".windycivi" / "errors" / "orphaned_placeholders_tracking.json"
    )

    if tracking_file.exists():
        with open(tracking_file, "r", encoding="utf-8") as f:
            return json.load(f)

    return {}


def save_orphan_tracking(repo_root: Path, tracking_data: Dict) -> None:
    """Save orphan tracking data to persistent file."""
    tracking_file = (
        repo_root / ".windycivi" / "errors" / "orphaned_placeholders_tracking.json"
    )
    tracking_file.parent.mkdir(parents=True, exist_ok=True)

    with open(tracking_file, "w", encoding="utf-8") as f:
        json.dump(tracking_data, f, indent=2, sort_keys=True)


def _when(stamp: Optional[str]) -> Optional[datetime]:
    """A first_seen as a time (they carry different offsets: "Z", "+00:00",
    "-05:00"), or None."""
    try:
        when = datetime.fromisoformat(str(stamp).replace("Z", "+00:00"))
    except ValueError:
        return None
    return when if when.tzinfo else None


# What a placeholder folder holds (handlers/vote_event.py, file_votes). A folder
# with anything else in it is never folded or removed.
_PLACEHOLDER_ENTRIES = {"placeholder.json", VOTE_EVENT_LOG_FILE, "files"}

def fold_into_bill(
    ghost: Path, bill: Path, first_seen: Optional[str],
    repo_root: Optional[Path] = None, session_start: Optional[str] = None,
) -> Optional[Dict[str, int]]:
    """Fold placeholder folder `ghost` into the real bill `bill` (the one bill whose
    name matches ignoring case and spaces), then remove `ghost`. Returns counts, or
    None when `ghost` holds something other than a placeholder and its votes (then
    nothing is changed).

    The bill's log keeps every line it has; lines go only at its end. For each vote
    in the ghost (its last line per id, as readers show it), matched with the log
    rules' own _find_vote:
    - The bill doesn't have it: the ghost's lines for it are appended, each with
      its own first_seen (a vote that came before its bill and isn't in tonight's
      scrape).
    - The bill's last line for it was written by this run (`first_seen`), is the
      same version, and the ghost saw it earlier: that line takes the ghost's
      first_seen. It was filed tonight only because the bill now has the folder,
      so it isn't news. Only a line this run wrote is changed, before anything is
      committed.
    - The bill's last line is another version, older than the ghost's: the ghost's
      is appended as a correction under the bill's id, with its own first_seen.
    - Otherwise (the bill's version is as new or newer) nothing changes.

    First, the ghost's lines from earlier nights that aren't the bill's
    (utils/set_aside.py, with the session's start `session_start`) go to its
    SET_ASIDE_FILE under `repo_root`, and are not folded in.
    """
    entries = set(os.listdir(ghost))
    files_dir = ghost / "files"
    if entries - _PLACEHOLDER_ENTRIES or (files_dir.is_dir() and os.listdir(files_dir)):
        print(f"   ⚠️  {ghost.name} matches {bill.name} but holds other files; left as it is")
        return None

    ghost_lines = read_lines(ghost / VOTE_EVENT_LOG_FILE)
    aside = {}
    if repo_root is not None and ghost_lines:
        aside = A.earlier_lines_to_set_aside(ghost_lines, bill / "metadata.json", session_start, first_seen)
    if aside:
        raws = A.raw_lines(ghost / VOTE_EVENT_LOG_FILE)
        assert len(raws) == len(ghost_lines)
        # Not recorded twice: a vote tonight's filing already set aside for the bill.
        done = A.set_aside_already(repo_root, bill)
        A.write(repo_root, bill, "folded", [
            (raws[at], aside[at]) for at in sorted(aside)
            if A.identity(ghost_lines[at].get("vote_event") or {}) not in done
        ], first_seen, ghost)
        A.say(bill, len(aside), "folded")

    ghost_by_id: Dict[str, List[dict]] = {}
    for at, line in enumerate(ghost_lines):
        if at not in aside:
            ghost_by_id.setdefault(line.get("id"), []).append(line)

    path = bill / VOTE_EVENT_LOG_FILE
    existing = read_lines(path)
    taken = {line.get("id") for line in existing}
    to_add: List[dict] = []
    retimed: Dict[int, str] = {}  # index in `existing` -> the ghost's first_seen
    stats = {"votes_moved": 0, "corrections_moved": 0, "first_seen_kept": 0, "set_aside": len(aside)}
    for lines in ghost_by_id.values():
        shown = lines[-1]
        match = _find_vote(existing + to_add, shown["vote_event"])
        if match is None:
            # One id for the vote and its corrections: readers take the last line per id.
            first = dict(lines[0])
            _unique_id(first, taken, vote_keys(first["vote_event"]))
            to_add += [{**line, "id": first["id"]} for line in lines]
            stats["votes_moved"] += 1
            continue
        at = max(i for i, l in enumerate(existing + to_add) if l.get("id") == match["id"])
        last = (existing + to_add)[at]
        same = vote_substance(last["vote_event"]) == vote_substance(shown["vote_event"])
        ghost_seen, bill_seen = _when(shown.get("first_seen")), _when(last.get("first_seen"))
        tonight = first_seen is not None and last.get("first_seen") == first_seen
        if same:
            if tonight and at < len(existing) and ghost_seen and bill_seen and ghost_seen < bill_seen:
                retimed[at] = shown["first_seen"]
        elif not tonight and ghost_seen and bill_seen and ghost_seen > bill_seen:
            to_add.append({**shown, "id": match["id"]})
            stats["corrections_moved"] += 1

    if retimed:
        # Rewrite only the lines this run wrote (their first_seen is this run's);
        # every other line stays byte for byte.
        # Split as bytes: str.splitlines() also splits on U+2028 and others inside a vote.
        raw = [r for r in path.read_bytes().splitlines(keepends=True) if r.strip()]
        assert len(raw) == len(existing)
        for at, seen in retimed.items():
            assert existing[at].get("first_seen") == first_seen
            raw[at] = (dumps({**existing[at], "first_seen": seen}) + "\n").encode("utf-8")
        path.write_bytes(b"".join(raw))
        stats["first_seen_kept"] = len(retimed)
    _append(path, to_add, "vote_event", keep_order=True)
    shutil.rmtree(ghost)
    return stats


def cleanup_placeholders(
    repo_root: Path, first_seen: Optional[str] = None, starts: Optional[Dict[str, str]] = None,
) -> Dict[str, int]:
    """
    Clean up placeholder.json files after all processing is complete.

    Process:
    1. Load existing orphan tracking data
    2. Find all placeholder.json files in bill folders
    3. Check if the bill has metadata.json (real bill data)
    4. If yes: set aside the folder's votes that aren't the bill's (utils/set_aside.py,
       earlier_lines_to_set_aside), delete the placeholder and remove from tracking
    5. If not, but exactly one real bill matches its name ignoring case and spaces
       (BillFolders.resolve, the rule votes are filed by): fold the folder into
       that bill (fold_into_bill) and remove it from tracking
    6. Otherwise: keep it and update tracking (first_seen, last_seen, occurrence_count)

    Args:
        repo_root: Path to the git repository root
        first_seen: this run's stamp (the scrape's commit time), so a vote filed
            tonight under its bill can keep the earlier first_seen its placeholder
            folder had
        starts: session -> start date (session_starts, from the scrape's
            jurisdiction file). A session without one sets no votes aside, and
            the log says so once.

    Returns:
        Dict with stats:
        - placeholders_found: Total placeholders discovered
        - placeholders_deleted: Placeholders removed (bill exists)
        - orphans_found: Placeholders kept (bill missing)
        - new_orphans: Orphans found for the first time
        - resolved_orphans: Orphans that now have bills
        - folded: placeholder folders folded into a bill named differently
        - votes_set_aside: vote lines taken out of a placeholder folder's log, not the
          bill's (utils/set_aside.py)
    """
    print("\n🧹 Cleaning up placeholder files...")

    current_timestamp = datetime.now().isoformat()

    # Load existing tracking
    orphan_tracking = load_orphan_tracking(repo_root)

    placeholders_found = 0
    placeholders_deleted = 0
    orphans_current_run = set()  # Bill IDs found as orphans this run
    new_orphans = 0
    resolved_orphans = 0
    folded = 0
    set_aside = 0
    starts = A.NoFile() if starts is None else starts
    folders = BillFolders()

    def start_of(session: str) -> Optional[str]:
        return A.session_start(starts, session)

    # Find all placeholder.json files in bill folders
    # Pattern: country:us/state:*/sessions/*/bills/*/placeholder.json
    for placeholder_file in sorted(repo_root.rglob("**/bills/*/placeholder.json")):
        placeholders_found += 1
        bill_folder = placeholder_file.parent
        metadata_file = bill_folder / "metadata.json"

        # Extract bill info for reporting
        bill_id = bill_folder.name
        session_folder = bill_folder.parent.parent
        session_id = session_folder.name

        if metadata_file.exists():
            # Bill exists! Its earlier votes become the bill's, unless they aren't
            # its (utils/set_aside.py). Then the placeholder is redundant - delete it
            log = bill_folder / VOTE_EVENT_LOG_FILE
            lines = read_lines(log)
            if any(line.get("first_seen") != first_seen for line in lines):
                aside = A.earlier_lines_to_set_aside(lines, metadata_file, start_of(session_id), first_seen)
                if aside:
                    raws = A.raw_lines(log)
                    assert len(raws) == len(lines)
                    # Not recorded twice: a vote already set aside for the bill.
                    done = A.set_aside_already(repo_root, bill_folder)
                    A.write(repo_root, bill_folder, "took_placeholder", [
                        (raws[at], aside[at]) for at in sorted(aside)
                        if A.identity(lines[at].get("vote_event") or {}) not in done
                    ], first_seen)
                    kept = [r for at, r in enumerate(raws) if at not in aside]
                    if kept:
                        log.write_bytes(b"".join(kept))
                    else:
                        log.unlink()
                    set_aside += len(aside)
                    A.say(bill_folder, len(aside), "took_placeholder")
            placeholder_file.unlink()
            placeholders_deleted += 1
            print(f"   ✓ Deleted placeholder for {bill_id} (bill exists)")

            # If this bill was tracked as orphan, it's now resolved!
            if bill_id in orphan_tracking:
                resolved_orphans += 1
                print(
                    f"   🎉 Resolved orphan: {bill_id} (was orphaned for {orphan_tracking[bill_id]['occurrence_count']} runs)"
                )
                del orphan_tracking[bill_id]
            continue

        target, _ = folders.resolve(bill_folder)
        moved = None
        if target != bill_folder:
            start = start_of(target.parent.parent.name) if (
                bill_folder / VOTE_EVENT_LOG_FILE).exists() else None
            moved = fold_into_bill(bill_folder, target, first_seen, repo_root, start)
        if moved is not None:
            folded += 1
            set_aside += moved["set_aside"]
            placeholders_deleted += 1
            print(
                f"   🔗 Folded {bill_id} into {target.name} (same bill, named differently): "
                f"{moved['votes_moved']} vote(s) and {moved['corrections_moved']} correction(s) moved, "
                f"{moved['first_seen_kept']} kept their earlier first_seen"
            )
            if bill_id in orphan_tracking:
                resolved_orphans += 1
                del orphan_tracking[bill_id]
        else:
            # Orphan! Bill never came through, but we have votes/events for it
            orphans_current_run.add(bill_id)

            # Check what data we do have: votes recorded for this bill. (Events
            # never land in a bill folder -- they go to sessions/{s}/events/ --
            # so event_count stays 0; kept for existing tracking files.)
            vote_ids = {
                line.get("id")
                for line in read_lines(bill_folder / VOTE_EVENT_LOG_FILE)
            }
            vote_count = len(vote_ids)
            event_count = 0

            # Update tracking
            if bill_id in orphan_tracking:
                # Existing orphan - update last_seen and increment count
                orphan_tracking[bill_id]["last_seen"] = current_timestamp
                orphan_tracking[bill_id]["occurrence_count"] += 1
                orphan_tracking[bill_id]["vote_count"] = vote_count
                orphan_tracking[bill_id]["event_count"] = event_count
                print(
                    f"   ⚠️  Orphan: {bill_id} (session {session_id}) - "
                    f"seen {orphan_tracking[bill_id]['occurrence_count']} times, "
                    f"{vote_count} votes, {event_count} events"
                )
            else:
                # New orphan - initialize tracking
                orphan_tracking[bill_id] = {
                    "first_seen": current_timestamp,
                    "last_seen": current_timestamp,
                    "occurrence_count": 1,
                    "session": session_id,
                    "vote_count": vote_count,
                    "event_count": event_count,
                    "path": str(bill_folder.relative_to(repo_root)),
                }
                new_orphans += 1
                print(
                    f"   🆕 New orphan: {bill_id} (session {session_id}) - "
                    f"{vote_count} votes, {event_count} events"
                )

    # Save updated tracking. Also when it's now empty: a file left as it was would
    # still list the orphans just resolved (the audit counts its entries).
    tracking_file = repo_root / ".windycivi" / "errors" / "orphaned_placeholders_tracking.json"
    if orphan_tracking or tracking_file.exists():
        save_orphan_tracking(repo_root, orphan_tracking)
    if orphan_tracking:
        print(
            f"\n📋 Orphan tracking updated: .windycivi/errors/orphaned_placeholders_tracking.json"
        )
        print(f"   Total orphans being tracked: {len(orphan_tracking)}")

        # Show chronic orphans (seen 3+ times)
        chronic_orphans = {
            bid: data
            for bid, data in orphan_tracking.items()
            if data["occurrence_count"] >= 3
        }
        if chronic_orphans:
            print(f"   ⚠️  Chronic orphans (3+ occurrences): {len(chronic_orphans)}")
            for bill_id, data in list(chronic_orphans.items())[:5]:  # Show first 5
                print(f"      - {bill_id}: {data['occurrence_count']} times")

        print(f"\n   Review for:")
        print(f"   - Typos in vote/event bill identifiers")
        print(f"   - Bills that exist but weren't scraped")
        print(f"   - Data quality issues from the source")

    # Summary
    print(f"\n✨ Placeholder cleanup complete:")
    print(f"   Found: {placeholders_found}")
    print(f"   Deleted: {placeholders_deleted} (bills exist)")
    if folded:
        print(f"   Folded into a bill named differently: {folded}")
    if set_aside:
        print(f"   ⚠️  Vote lines set aside, not their bill's: {set_aside} (.windycivi/errors/{A.SET_ASIDE_FILE})")
    print(f"   Orphaned: {len(orphan_tracking)} (bills missing)")
    if new_orphans > 0:
        print(f"   New orphans: {new_orphans}")
    if resolved_orphans > 0:
        print(f"   Resolved: {resolved_orphans} 🎉")

    return {
        "placeholders_found": placeholders_found,
        "placeholders_deleted": placeholders_deleted,
        "orphans_found": len(orphan_tracking),
        "new_orphans": new_orphans,
        "resolved_orphans": resolved_orphans,
        "folded": folded,
        "votes_set_aside": set_aside,
    }
