import click
from datetime import datetime, timezone
from pathlib import Path
from tempfile import mkdtemp

from utils.timestamp_tracker import (
    read_latest_timestamps,
    LatestTimestamps,
)

from utils.io_utils import load_json_files
from utils.file_utils import ensure_session_mapping
from utils.process_utils import process_and_save
from postprocessors.event_bill_linker import link_events_to_bills_pipeline
from postprocessors.cleanup_placeholders import cleanup_placeholders
from utils.set_aside import session_starts
from utils.file_utils import verify_folder_exists
from utils.log_jsonl import has_legacy_logs

session_mapping = {}


@click.command()
@click.option(
    "--state",
    required=True,
    help="Jurisdiction code to process.",
)
@click.option(
    "--openstates-data-folder",
    type=click.Path(exists=True, file_okay=False, dir_okay=True, path_type=Path),
    required=True,
    help="Path to the input folder containing JSON files.",
)
@click.option(
    "--git-repo-folder",
    type=click.Path(file_okay=False, dir_okay=True, path_type=Path),
    required=True,
    help="Path to the output folder where processed files will be saved.",
)
@click.option(
    "--expected-session",
    default=None,
    help=(
        "If set, bills/events/votes whose legislative_session doesn't match this "
        "value are routed to .windycivi/errors/wrong_session/ instead of being "
        "processed. Use this once a repo is scoped to a single session (a session "
        "pair from actions/pipeline-manager/jurisdictions.yml) to guard against stray data "
        "from an unexpected session silently landing in this repo."
    ),
)
@click.option(
    "--first-seen",
    default=None,
    help=(
        "When the raw scrape being formatted was committed to the scraper repo "
        "(ISO 8601, e.g. `git log -1 --format=%cI`). Stamped as `first_seen` on "
        "every action and vote this run logs. Defaults to now, for local runs."
    ),
)
def main(
    state: str,
    openstates_data_folder: Path,
    git_repo_folder: Path,
    expected_session: str = None,
    first_seen: str = None,
):
    state_abbr = state.lower()

    # A repo still in the old one-file-per-action layout must be converted (with
    # the backfill from the raw history) before this formatter writes to it;
    # otherwise one bill's history would be split across both layouts.
    if has_legacy_logs(git_repo_folder):
        raise click.ClickException(
            f"{git_repo_folder} still has old-style logs/ folders. Convert it first: "
            "python3 convert_logs.py <repo> (see actions/format/docs/DATA_STRUCTURES.md)."
        )

    if not first_seen:
        first_seen = datetime.now(timezone.utc).isoformat(timespec="seconds")
    print(f"🕒 Logging new entries with first_seen={first_seen}")

    # New v2.0 structure: .windycivi/ contains all pipeline metadata
    windycivi_folder = git_repo_folder / ".windycivi"
    errors_folder = windycivi_folder / "errors"
    event_archive_folder = errors_folder / "event_archive"

    # Flattened files (no {state}.json subfolder since each repo is state-specific)
    bill_session_mapping_file = windycivi_folder / "bill_session_mapping.json"
    sessions_file = windycivi_folder / "sessions.json"
    session_log_path = windycivi_folder / "new_sessions_added.txt"

    # repo_root is where country:us/ lives (no data_output/data_processed wrapper)
    repo_root = git_repo_folder

    # Ensure output folders exist
    errors_folder.mkdir(parents=True, exist_ok=True)
    event_archive_folder.mkdir(parents=True, exist_ok=True)
    windycivi_folder.mkdir(parents=True, exist_ok=True)

    # Read latest timestamps using the output folder
    latest_timestamps: LatestTimestamps = read_latest_timestamps(git_repo_folder)
    print(f"💬 Latest timestamps: {latest_timestamps}")

    # 1. Verify input_folder exists
    verify_folder_exists(openstates_data_folder)
    # 2. Ensure state specific session mapping is available (from .windycivi/sessions.json)
    session_mapping.update(
        ensure_session_mapping(state_abbr, windycivi_folder, openstates_data_folder)
    )

    # 3. Load and parse all input JSON files
    all_json_files = load_json_files(
        openstates_data_folder,
        event_archive_folder,
        errors_folder,
        latest_timestamps,
    )

    # 4. Route and process by handler (returns counts)
    counts = process_and_save(
        state_abbr,
        all_json_files,
        errors_folder,
        session_mapping,
        session_log_path,
        repo_root,
        latest_timestamps,
        git_repo_folder,
        expected_session=expected_session,
        first_seen=first_seen,
    )

    # 5. Link archived event logs to state sessions and save
    event_stats = None
    if event_archive_folder.exists():
        print("Linking event references to related bills...")
        event_stats = link_events_to_bills_pipeline(
            state_abbr,
            event_archive_folder,
            repo_root,
            errors_folder,
            bill_session_mapping_file,
            sessions_file,
        )
    else:
        print(
            f"⚠️ Event archive folder {event_archive_folder} does not exist. Skipping event linking.\n🚀 Processing complete."
        )

    # 6. Cleanup placeholder files (post-processing)
    cleanup_stats = cleanup_placeholders(
        repo_root, first_seen=first_seen, starts=session_starts(openstates_data_folder)
    )

    print("\n📊 Processing summary:")
    print(f"Bills saved: {counts.get('bills', 0)}")
    print(f"Vote events saved: {counts.get('votes', 0)}")
    print(f"Placeholders cleaned: {cleanup_stats['placeholders_deleted']}")
    set_aside = counts.get("votes_set_aside", 0) + cleanup_stats.get("votes_set_aside", 0)
    if set_aside:
        # Tonight's votes not logged as their bill's, and lines taken out of placeholder logs.
        print(f"Votes set aside: {set_aside} (not their bill's; .windycivi/errors/placeholder_votes_set_aside.jsonl)")
    if cleanup_stats["orphans_found"] > 0:
        print(f"⚠️  Orphaned bills found: {cleanup_stats['orphans_found']} (see report)")
    if event_stats:
        # The action reads these lines for the run's summary. A failed event doesn't fail
        # the run (tonight's bills still land), but the summary and an annotation say so.
        print(f"Events linked to bills: {event_stats['linked']}")
        print(f"Events failed: {event_stats['failed']}")
        print(f"Events waiting for their bill: {event_stats['no_bill_found']}")
        print(f"Events naming no bill: {event_stats['no_bill_reference']}")
        if event_stats["failed"]:
            print(
                f"⚠️  {event_stats['failed']} events found their bill but weren't saved "
                "(see .windycivi/errors/event_failed/)"
            )


if __name__ == "__main__":
    main(auto_envvar_prefix="OSDF")
