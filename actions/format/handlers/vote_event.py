import json
from pathlib import Path
from typing import Optional
from utils.file_utils import (
    format_timestamp,
    validate_required_field,
)
from utils import set_aside
from utils.log_jsonl import _find_vote, append_votes, vote_event_line
from utils.timestamp_tracker import (
    update_latest_timestamp,
    to_dt_obj,
    LatestTimestamps,
)
from utils.path_utils import BillFolders, build_bill_path


def handle_vote_event(
    STATE_ABBR: str,
    data: dict[str, any],
    DATA_PROCESSED_FOLDER: Path,
    DATA_NOT_PROCESSED_FOLDER: Path,
    filename: str,
    latest_timestamps: LatestTimestamps,
    first_seen: Optional[str] = None,
    pending_votes: Optional[dict[Path, list]] = None,
) -> bool:
    """
    Handles a vote_event JSON file by queuing the vote in `pending_votes` (bill
    folder -> lines), which process_and_save files with file_votes once per bill,
    after tonight's bills are written, so the log rules see every version of a
    vote in the scrape at once (utils/log_jsonl.py, select_new_votes) and the vote
    finds its bill even when the bill comes later in the scrape. Without
    `pending_votes` the vote is filed now.
       Every vote in the scrape is checked, whatever its date: the old "newer
       than the newest vote seen" gate silently dropped votes that arrived late
       (10,476 across 14 states as of 2026-11-24).

    Skips and logs errors if bill_identifier is missing.
    """

    referenced_bill_id = validate_required_field(
        data,
        "bill_identifier",
        filename,
        DATA_NOT_PROCESSED_FOLDER,
        "from_handle_vote_event_missing_bill_identifier",
        "Vote missing bill_identifier",
    )
    if not referenced_bill_id:
        return False

    session_id = data.get("legislative_session", "unknown-session")

    # Use centralized path builder
    save_path = build_bill_path(
        DATA_PROCESSED_FOLDER, STATE_ABBR, session_id, referenced_bill_id
    )

    # Keep the vote watermark current; audits report it. It no longer gates anything.
    date = data.get("start_date")
    timestamp = format_timestamp(date)
    # format_timestamp returns None (not "unknown") for a missing/unparseable
    # date. Such a vote is still logged; it just can't move the watermark.
    if not timestamp:
        print(
            f"⚠️ Vote Event {referenced_bill_id} has unrecognized timestamp format: {date}"
        )
    else:
        current_dt = to_dt_obj(timestamp)
        latest_timestamps["vote_events"] = update_latest_timestamp(
            "vote_events",
            current_dt,
            latest_timestamps["vote_events"],
            latest_timestamps,
        )

    line = vote_event_line(data, first_seen)
    if pending_votes is None:
        file_votes({save_path: [line]}, STATE_ABBR)
    else:
        pending_votes.setdefault(save_path, []).append(line)
    return True


def file_votes(
    pending_votes: dict[Path, list],
    STATE_ABBR: str,
    findings: Optional[list] = None,
    relabelled: Optional[dict] = None,
    starts: Optional[dict[str, str]] = None,
    repo_root: Optional[Path] = None,
    first_seen: Optional[str] = None,
) -> dict[str, int]:
    """Write each bill's votes (bill folder -> every line tonight's scrape holds
    for it) with append_votes, once per bill.

    A vote goes to its bill's folder when that folder is a real bill (has
    metadata.json), else to the one real bill whose name matches ignoring case and
    spaces (utils/path_utils.py, BillFolders.resolve). Only when there is none, or
    the match is ambiguous, does it get a folder of its own with a placeholder.json
    (postprocessors/cleanup_placeholders.py tracks it as an orphan). Returns counts
    for the run's summary: votes filed under a bill named differently, votes left
    with a placeholder because two real bills matched, and votes set aside.

    With `starts` (session -> start date, utils/set_aside.py) and `repo_root`, a vote
    new to a real bill that isn't the bill's (dated before the session's start and
    before the bill's first action) is set aside instead of logged.
    """
    folders = BillFolders()
    by_target: dict[Path, list] = {}
    stats = {"matched_ignoring_case": 0, "ambiguous": 0, "set_aside": 0}
    for bill_dir, lines in pending_votes.items():
        target, ambiguous = folders.resolve(bill_dir)
        if target != bill_dir:
            stats["matched_ignoring_case"] += len(lines)
        if ambiguous:
            stats["ambiguous"] += len(lines)
            print(
                f"⚠️ Votes for {bill_dir.name} kept in their own folder: real bills "
                f"{', '.join(ambiguous)} differ from it only in case or spaces"
            )
        by_target.setdefault(target, []).extend(lines)

    for bill_dir, lines in by_target.items():
        if starts is not None and repo_root is not None and (bill_dir / "metadata.json").is_file():
            kept = set_aside.filter_filed(repo_root, bill_dir, lines, starts, first_seen, _find_vote)
            stats["set_aside"] += len(lines) - len(kept)
            lines = kept
        if not (bill_dir / "metadata.json").is_file():
            (bill_dir / "files").mkdir(parents=True, exist_ok=True)
            placeholder_file = bill_dir / "placeholder.json"
            if not placeholder_file.exists():
                identifier = lines[0].get("bill_id") or bill_dir.name
                with open(placeholder_file, "w", encoding="utf-8") as f:
                    json.dump({"identifier": identifier, "placeholder": True}, f, indent=2)
        append_votes(bill_dir, lines, STATE_ABBR, findings=findings, relabelled=relabelled)

    if stats["matched_ignoring_case"]:
        print(
            f"🔗 {stats['matched_ignoring_case']} vote(s) filed under a bill whose "
            "identifier differs only in case or spaces"
        )
    return stats
