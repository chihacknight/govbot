"""
Path Utilities

This module provides utilities for building consistent file paths across
the data processing pipeline. Uses unified path structure for federal and
state data (both use state:{code} pattern).
"""

import os
import re
from pathlib import Path
from typing import Optional


def build_data_path(
    repo_root: Path,
    state_abbr: str,
    data_type: str,
    session_id: str,
    identifier: str,
) -> Path:
    """
    Build a standardized path for processed data.

    Args:
        repo_root: Root of the git repository (caller repo)
        state_abbr: State abbreviation ('usa', 'ca', 'tx', etc.)
        data_type: Type of data ('bills', 'events', 'vote_events')
        session_id: Legislative session ID
        identifier: Unique identifier for the item (bill_id, event_id, etc.)

    Returns:
        Complete Path object for the item's folder

    Examples:
        >>> build_data_path(base, 'usa', 'bills', '119', 'HR1')
        Path('country:us/state:usa/sessions/119/bills/HR1')

        >>> build_data_path(base, 'ca', 'bills', '2023', 'AB123')
        Path('country:us/state:ca/sessions/2023/bills/AB123')
    """
    return (
        repo_root
        / "country:us"
        / f"state:{state_abbr.lower()}"
        / "sessions"
        / session_id
        / data_type
        / identifier
    )


def build_bill_path(
    repo_root: Path,
    state_abbr: str,
    session_id: str,
    bill_identifier: str,
) -> Path:
    """
    Build path for a bill folder.

    Args:
        repo_root: Root of the git repository (caller repo)
        state_abbr: State abbreviation
        session_id: Legislative session ID
        bill_identifier: Bill identifier (e.g., 'HR 1')

    Returns:
        Path to bill folder
    """
    bill_id = bill_identifier.replace(" ", "")
    return build_data_path(repo_root, state_abbr, "bills", session_id, bill_id)


def bill_folder_key(name: str) -> str:
    """A bill folder name ignoring case and spaces: "SJRes 204", "SJRes204" and
    "SJRES204" are one key."""
    return re.sub(r"\s+", "", name).casefold()


class BillFolders:
    """Which bill folders are real bills (have metadata.json), read from the
    directory listing, so the answer is the same on a case-insensitive disk (macOS)
    as on the Linux runner. Read once per bills/ folder, after tonight's bills are
    written."""

    def __init__(self) -> None:
        self._real: dict[Path, tuple[set[str], dict[str, list[str]]]] = {}

    def _index(self, bills_dir: Path) -> tuple[set[str], dict[str, list[str]]]:
        if bills_dir not in self._real:
            names: set[str] = set()
            by_key: dict[str, list[str]] = {}
            if bills_dir.is_dir():
                for name in sorted(os.listdir(bills_dir)):
                    if (bills_dir / name / "metadata.json").is_file():
                        names.add(name)
                        by_key.setdefault(bill_folder_key(name), []).append(name)
            self._real[bills_dir] = (names, by_key)
        return self._real[bills_dir]

    def resolve(self, bill_dir: Path) -> tuple[Path, Optional[list[str]]]:
        """The folder a vote for `bill_dir` belongs in, and the names of the real
        bills that made the match ambiguous (None when it isn't).

        The folder itself when it's a real bill. Otherwise the one real bill whose
        name matches ignoring case and spaces: the U.S. Senate's roll calls name
        "SJRes 204" while the bill scraper says "SJRES 204" (109 placeholder folders
        in usa-119 on 2026-12-12). With no match, or two real bills that differ
        only in case or spaces, the vote keeps its own folder (a placeholder), so
        two different bills are never merged."""
        names, by_key = self._index(bill_dir.parent)
        if bill_dir.name in names:
            return bill_dir, None
        matches = by_key.get(bill_folder_key(bill_dir.name), [])
        if len(matches) == 1:
            return bill_dir.parent / matches[0], None
        return bill_dir, (matches if matches else None)


def build_event_path(
    repo_root: Path,
    state_abbr: str,
    session_id: str,
    event_identifier: str,
) -> Path:
    """
    Build path for an event folder.

    Args:
        repo_root: Root of the git repository (caller repo)
        state_abbr: State abbreviation
        session_id: Legislative session ID
        event_identifier: Event identifier

    Returns:
        Path to event folder
    """
    return build_data_path(
        repo_root, state_abbr, "events", session_id, event_identifier
    )


def build_vote_event_path(
    repo_root: Path,
    state_abbr: str,
    session_id: str,
    vote_identifier: str,
) -> Path:
    """
    Build path for a vote event folder.

    Args:
        repo_root: Root of the git repository (caller repo)
        state_abbr: State abbreviation
        session_id: Legislative session ID
        vote_identifier: Vote event identifier

    Returns:
        Path to vote event folder
    """
    return build_data_path(
        repo_root, state_abbr, "vote_events", session_id, vote_identifier
    )
