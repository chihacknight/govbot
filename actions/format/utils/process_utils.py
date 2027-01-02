import click
from typing import Optional
from pathlib import Path
from collections.abc import Callable
from handlers import bill, vote_event, event
from utils.bill_guards import BillGuards
from utils.set_aside import new_run, starts_of
from utils.file_utils import record_error_file
from utils.timestamp_tracker import write_latest_timestamp_file, LatestTimestamps


def route_handler(
    STATE_ABBR: str,
    filename: str,
    data: dict,
    DATA_NOT_PROCESSED_FOLDER: Path,
    DATA_PROCESSED_FOLDER: Path,
    latest_timestamps: LatestTimestamps,
    output_folder: Path,
    first_seen: Optional[str] = None,
    pending_votes: Optional[dict[Path, list]] = None,
    guards: Optional[BillGuards] = None,
) -> Optional[str]:

    if "bill_" in filename:
        success = bill.handle_bill(
            STATE_ABBR,
            data,
            DATA_PROCESSED_FOLDER,
            DATA_NOT_PROCESSED_FOLDER,
            filename,
            latest_timestamps,
            first_seen=first_seen,
            guards=guards,
        )
        return "bill" if success else None

    elif "vote_event_" in filename:
        success = vote_event.handle_vote_event(
            STATE_ABBR,
            data,
            DATA_PROCESSED_FOLDER,
            DATA_NOT_PROCESSED_FOLDER,
            filename,
            latest_timestamps,
            first_seen=first_seen,
            pending_votes=pending_votes,
        )
        return "vote_event" if success else None

    elif "event_" in filename:
        success = event.handle_event(
            STATE_ABBR,
            data,
            DATA_PROCESSED_FOLDER,
            DATA_NOT_PROCESSED_FOLDER,
            filename,
            latest_timestamps,
        )
        return "event" if success else None

    else:
        print(f"❓ Unrecognized file type: {filename}")
        return None


def skip_reason(
    data: dict, SESSION_MAPPING: dict[str, dict[str, str]], expected_session: Optional[str]
) -> Optional[str]:
    """The errors folder a scraped file goes to instead of being handled, or None. The nightly
    loop and its pre-pass (handlers/bill.py scrape_action_keys) both use it, so the pre-pass
    reads only the files the loop handles."""
    session = data.get("legislative_session")
    if not session:
        return "missing_session"
    if not SESSION_MAPPING.get(session):
        return "unknown_session"
    if expected_session and session != expected_session:
        return "wrong_session"
    return None


def process_and_save(
    STATE_ABBR: str,
    data: list[tuple[str, dict]],
    DATA_NOT_PROCESSED_FOLDER: Path,
    SESSION_MAPPING: dict[str, dict[str, str]],
    SESSION_LOG_PATH: Path,
    DATA_PROCESSED_FOLDER: Path,
    latest_timestamps: LatestTimestamps,
    output_folder: Path,
    expected_session: Optional[str] = None,
    first_seen: Optional[str] = None,
) -> dict[str, int]:
    bill_count = 0
    event_count = 0
    vote_event_count = 0
    # Each bill's votes are written once, after the whole scrape is read, so each
    # vote finds its bill even if the bill came later (see handle_vote_event).
    pending_votes: dict[Path, list] = {}
    # Guards on tonight's bills (empty fields kept, scraper regressions flagged).
    guards = BillGuards(DATA_NOT_PROCESSED_FOLDER, STATE_ABBR, first_seen)
    # Session start dates, from the scrape's jurisdiction file (utils/set_aside.py).
    new_run()
    jurisdictions = sorted(((f, d) for f, d in data if f.startswith("jurisdiction_")), key=lambda fd: fd[0])
    starts = starts_of(jurisdictions[0][1] if jurisdictions else None)
    guards.scrape_actions = bill.scrape_action_keys(
        STATE_ABBR,
        [(f, d) for f, d in data if skip_reason(d, SESSION_MAPPING, expected_session) is None],
        DATA_PROCESSED_FOLDER,
    )

    for filename, data in data:
        session = data.get("legislative_session")
        if not session and filename.startswith("event_"):
            # An event without a session (usa's have none) is already in errors/event_archive/
            # (load_json_files), where the linker finds its bill's session. A copy in
            # missing_session/ too, under the scraper's uuid name, would be left behind once linked.
            continue
        if not session:
            print(f"⚠️ Skipping {filename}, missing legislative_session")
            record_error_file(
                DATA_NOT_PROCESSED_FOLDER, "missing_session", filename, data
            )
            continue

        # An unknown session (sessions are fetched automatically via API in
        # ensure_session_mapping()) or not this repo's: this repo is meant to hold exactly one
        # session's data (a session pair from actions/pipeline-manager/jurisdictions.yml). If the
        # scraper repo feeding this run isn't properly session-scoped, don't silently create a
        # second sessions/{id}/ folder here — route it to errors for a human to notice instead.
        reason = skip_reason(data, SESSION_MAPPING, expected_session)
        if reason == "wrong_session":
            print(
                f"⚠️ Skipping {filename}, session '{session}' does not match "
                f"expected session '{expected_session}'"
            )
        if reason:
            record_error_file(DATA_NOT_PROCESSED_FOLDER, reason, filename, data)
            continue

        result = route_handler(
            STATE_ABBR,
            filename,
            data,
            DATA_NOT_PROCESSED_FOLDER,
            DATA_PROCESSED_FOLDER,
            latest_timestamps,
            output_folder,
            first_seen=first_seen,
            pending_votes=pending_votes,
            guards=guards,
        )
        if result not in ("bill", "event", "vote_event"):
            print(f"⚠️ Unrecognized result from handler for {filename}: {result}")
            continue

        if result == "bill":
            bill_count += 1
        elif result == "event":
            event_count += 1
        elif result == "vote_event":
            vote_event_count += 1
    filed = vote_event.file_votes(pending_votes, STATE_ABBR, findings=guards.vote_keys, relabelled=guards.relabelled,
                                  starts=starts, repo_root=DATA_PROCESSED_FOLDER, first_seen=first_seen)
    vote_event_count -= filed["set_aside"]  # not the bills': not saved (utils/set_aside.py)
    guards.finish()
    write_latest_timestamp_file(output_folder, latest_timestamps)
    print("\n✅ File processing complete.")
    return {
        "bills": bill_count,
        "events": event_count,
        "votes": vote_event_count,
        "votes_set_aside": filed["set_aside"],
    }
