import json
import shutil
from pathlib import Path
from postprocessors.helpers import (
    load_bill_to_session_mapping,
    extract_bill_ids_from_event,
    run_handle_event,
)
from utils.file_utils import list_json_files
from utils.session_utils import load_session_mapping

FAILED_FOLDER = "event_failed"


def link_events_to_bills_pipeline(
    state_abbr: str,
    event_archive_folder: Path,
    repo_root: Path,
    errors_folder: Path,
    bill_session_mapping_file: Path,
    sessions_file: Path,
) -> dict[str, int]:
    """
    Main pipeline for linking events to bills and saving them in the correct folder.

    Returns counts: linked (saved to the session's events/), failed (a bill was found
    but saving failed; each is recorded in errors/event_failed/), no_bill_found (kept
    in errors/event_archive/ for a later night) and no_bill_reference (names no bill).
    """
    print("\n📦 Starting event-to-bill linking pipeline")

    session_mapping = load_session_mapping(sessions_file)
    bill_to_session = load_bill_to_session_mapping(
        bill_session_mapping_file,
        repo_root,
        session_mapping=session_mapping,
        force_rebuild=True,
    )

    print(f"📂 Loaded {len(bill_to_session)} bill-session mappings")

    # event_failed/ lists tonight's failures only (like invalid_json/): the scrape
    # brings every event again each night, so one that saves now is no longer an error.
    shutil.rmtree(errors_folder / FAILED_FOLDER, ignore_errors=True)
    stats = {"linked": 0, "failed": 0, "no_bill_found": 0, "no_bill_reference": 0}

    skipped = []
    for event_file in list_json_files(event_archive_folder):
        with open(event_file) as f:
            data = json.load(f)

        bill_ids = extract_bill_ids_from_event(data)
        if not bill_ids:
            stats["no_bill_reference"] += 1
            continue

        for bill_id in bill_ids:
            session_meta = bill_to_session.get(bill_id)
            if session_meta:
                error = run_handle_event(
                    state_abbr,
                    data,
                    session_meta[
                        "session_id"
                    ],  # Pass session ID (e.g., "119") not name
                    session_meta["date_folder"],
                    repo_root,
                    errors_folder,
                    bill_id,
                    filename=event_file.name,
                )
                _tally(stats, errors_folder, event_file.name, bill_id, data, error)
                event_file.unlink()
                missing_path = errors_folder / "missing_session" / event_file.name
                if missing_path.exists():
                    missing_path.unlink()
                break
        else:
            skipped.append((event_file, bill_ids))

    linked_before_retry = stats["linked"] + stats["failed"]
    if skipped:
        bill_to_session = load_bill_to_session_mapping(
            bill_session_mapping_file,
            repo_root,
            session_mapping=session_mapping,
            force_rebuild=True,
        )

        for event_file, bill_ids in skipped:
            for bill_id in bill_ids:
                session_meta = bill_to_session.get(bill_id)
                if session_meta:
                    with open(event_file) as f:
                        data = json.load(f)
                    error = run_handle_event(
                        state_abbr,
                        data,
                        session_meta[
                            "session_id"
                        ],  # Pass session ID (e.g., "119") not name
                        session_meta["date_folder"],
                        repo_root,
                        errors_folder,
                        bill_id,
                        filename=event_file.name,
                    )
                    _tally(stats, errors_folder, event_file.name, bill_id, data, error)
                    event_file.unlink()
                    missing_path = errors_folder / "missing_session" / event_file.name
                    if missing_path.exists():
                        missing_path.unlink()
                    break

        stats["no_bill_found"] = len(skipped) - (
            stats["linked"] + stats["failed"] - linked_before_retry
        )

    print("\n✅ Event-to-bill linking complete")
    return stats


def _tally(
    stats: dict, errors_folder: Path, filename: str, bill_id: str, data: dict, error
) -> None:
    """Count one event, and record it under errors/event_failed/ if it wasn't saved."""
    if error is None:
        stats["linked"] += 1
        return
    stats["failed"] += 1
    folder = errors_folder / FAILED_FOLDER
    folder.mkdir(parents=True, exist_ok=True)
    with open(folder / filename, "w", encoding="utf-8") as f:
        json.dump({"error": error, "bill_id": bill_id, "event": data}, f, indent=2)
