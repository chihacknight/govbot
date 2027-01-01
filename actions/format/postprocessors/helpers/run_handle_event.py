from handlers.event import handle_event
from pathlib import Path
from typing import Optional


def run_handle_event(
    state_abbr: str,
    event_data: dict,
    session_id: str,
    date_folder: str,
    data_processed_folder: Path,
    data_not_processed_folder: Path,
    bill_id: str,
    filename: str,
) -> Optional[str]:
    """
    Wrapper for handle_event that sets up paths and catches errors.

    Args:
        state_abbr (str): State abbreviation (e.g., 'il', 'ca').
        event_data (dict): The parsed event JSON.
        session_id (str): The session ID for folder structure (e.g., "119").
        date_folder (str): The date folder for the session (unused but kept for compatibility).
        data_processed_folder (Path): Base path for processed output.
        data_not_processed_folder (Path): Base path for skipped/error output.
        bill_id (str): The bill ID this event references.
        filename (str): Original event file name.

    Returns:
        None if the event was saved, otherwise the reason it wasn't. The caller
        counts and records failures: one bad event doesn't stop the run, but it is
        never silent. (Until 2027-01 this called handle_event with keyword names it
        no longer takes, so every event failed here and the run still ended green.)
    """
    try:
        # Create a minimal LatestTimestamps dict for events
        # Since events are post-processed, we don't update repository-level timestamps
        from utils.timestamp_tracker import get_default_timestamps
        latest_timestamps = get_default_timestamps()

        saved = handle_event(
            state_abbr,
            event_data,
            data_processed_folder,
            data_not_processed_folder,
            filename,
            latest_timestamps,
            session_id=session_id,
            referenced_bill_id=bill_id,
        )
        # handle_event's only False here is a missing start_date: its other one (no
        # bill_identifier) can't happen, since the linker always passes the bill.
        return None if saved else "not saved: missing start_date"
    except Exception as e:
        print(f"❌ Failed to handle event {filename}: {e}")
        return f"{type(e).__name__}: {e}"
