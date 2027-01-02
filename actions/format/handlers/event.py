from pathlib import Path
import hashlib
import json
import re
from typing import Any
from utils.file_utils import format_timestamp, validate_required_field
from utils.timestamp_tracker import (
    update_latest_timestamp,
    to_dt_obj,
    LatestTimestamps,
)


def clean_event_name(name: str) -> str:
    return re.sub(r"[^\w]+", "_", name.lower()).strip("_")[:40]


def event_file_name(data: dict[str, Any]) -> str:
    """The event's file name: {time}_{name cut at 40}_{8 hex of sha1(full name)}.json. The saved file and the
    waiting copy in errors/event_archive/ both use it, so one event is one file however many nights it's scraped.

    The cut name alone isn't unique: on usa-119 ("Committee on Energy and Natural Resources Hearings Held -
    S 1234 ...") 766 events gave only 425 names, and which event won each name depended on the file order. The
    hash of the full name gives each event its own file while no two share both date and name (none of
    usa-119's 766 do)."""
    timestamp = format_timestamp(data.get("start_date") or "")
    # format_timestamp gives None (not "unknown") for a date it can't read.
    if not timestamp or timestamp == "unknown":
        timestamp = "unknown"
    event_name = data.get("name", "event")
    name_hash = hashlib.sha1(str(event_name).encode("utf-8")).hexdigest()[:8]
    return f"{timestamp}_{clean_event_name(str(event_name))}_{name_hash}.json"


def handle_event(
    state_abbr: str,
    data: dict[str, any],
    repo_root: Path,
    errors_folder: Path,
    filename: str,
    latest_timestamps: LatestTimestamps,
    session_id: str = None,
    referenced_bill_id: str = None,
) -> bool:
    """
    Saves event JSON to the correct session folder under events,
    using a consistent timestamped format to match bill action logs.
    """
    event_id = data.get("_id") or filename.replace(".json", "")

    start_date = validate_required_field(
        data,
        "start_date",
        filename,
        errors_folder,
        "from_handle_event_missing_start_date",
        f"Event {event_id} missing start_date",
    )
    if not start_date:
        return False

    # Use provided referenced_bill_id if available (from event linking)
    # Otherwise, validate that bill_identifier exists in the data
    if referenced_bill_id is None:
        referenced_bill_id = validate_required_field(
            data,
            "bill_identifier",
            filename,
            errors_folder,
            "from_handle_event_missing_bill_identifier",
            "Event missing bill_identifier",
        )
        if not referenced_bill_id:
            return False

    timestamp = format_timestamp(start_date)
    # format_timestamp gives None (not "unknown") for a date it can't read.
    if not timestamp or timestamp == "unknown":
        print(f"⚠️ Event {event_id} has unrecognized timestamp format: {start_date}")
        timestamp = "unknown"
    else:
        current_dt = to_dt_obj(timestamp)
        latest_timestamps["events"] = update_latest_timestamp(
            "events", current_dt, latest_timestamps["events"], latest_timestamps
        )

    # Use provided session_id if available (from event linking), otherwise get from data
    if session_id is None:
        session_id = data.get("legislative_session", "unknown-session")

    # Build path to events folder
    # Events are saved as individual files directly in the events/ folder (not subdirectories)
    events_folder = (
        repo_root
        / "country:us"
        / f"state:{state_abbr.lower()}"
        / "sessions"
        / session_id
        / "events"
    )

    events_folder.mkdir(parents=True, exist_ok=True)

    output_file = events_folder / event_file_name(data)
    with open(output_file, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2)

    return True
