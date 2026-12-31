import click
from pathlib import Path
import sys
import json

# Add the current directory to the path
sys.path.append(str(Path(__file__).parent))

from utils.text_extraction import process_bills_in_batch
from utils.files_branch import FilesView, GitFailed, Refused
from utils.two_branch import StepFailed, TwoBranch


@click.command()
@click.option(
    "--state",
    required=True,
    help="Jurisdiction code to process (e.g., usa, wy, tx).",
)
@click.option(
    "--data-folder",
    type=click.Path(exists=True, file_okay=False, dir_okay=True, path_type=Path),
    required=True,
    help="Path to the repo root containing bill data (with country:us/ structure).",
)
@click.option(
    "--incremental",
    is_flag=True,
    help="Enable incremental processing - only extract text for bills that haven't been processed or have been updated.",
)
@click.option(
    "--files-view",
    type=click.Path(file_okay=False, path_type=Path),
    help="Two-branch mode (a fresh repo: originals in its refs/govbot/files, never on main): where to keep the "
    "blobless view of it (outside the checkout, e.g. $RUNNER_TEMP/files-view).",
)
@click.option(
    "--scratch",
    type=click.Path(file_okay=False, path_type=Path),
    help="Two-branch mode: where the bills being handled get their files/ (outside the checkout).",
)
@click.option(
    "--made-by",
    help="Two-branch mode: what made the substance lines, 'govbot substance builder <commit> (run <url>)'.",
)
@click.option(
    "--save-script",
    type=click.Path(exists=True, dir_okay=False, path_type=Path),
    help="Two-branch mode: scripts/save.sh, run every 30 minutes (pushes files, then main).",
)
def main(state: str, data_folder: Path, incremental: bool = False, files_view: Path = None,
         scratch: Path = None, made_by: str = None, save_script: Path = None):
    """
    Extract text from PDFs and XMLs in processed bill data.

    This tool processes existing bill data and extracts text from PDF and XML files
    found in the bill folders, creating _extracted.txt files for each document.
    """
    print(f"🚀 Starting text extraction for {state}")
    print(f"📁 Processing data in: {data_folder}")

    # Verify the data folder exists and has the expected structure
    if not data_folder.exists():
        print(f"❌ Data folder does not exist: {data_folder}")
        sys.exit(1)

    # Check if we have any bill data
    bill_folders = list(data_folder.glob("country:us/state:*/sessions/*/bills/*"))
    if not bill_folders:
        print(f"❌ No bill folders found in: {data_folder}")
        print("Expected structure: country:us/state:*/sessions/*/bills/*")
        sys.exit(1)

    print(f"📄 Found {len(bill_folders)} bill folders to process")

    two_branch = None
    if files_view:
        if not scratch:
            print("::error::--files-view needs --scratch")
            sys.exit(1)
        for p in (files_view, scratch):
            if p.resolve().is_relative_to(data_folder.resolve()):
                print(f"::error::{p} is inside the checkout: originals would end up on main")
                sys.exit(1)
        import subprocess
        url = subprocess.run(["git", "-C", str(data_folder), "remote", "get-url", "origin"],
                             capture_output=True, text=True, check=True).stdout.strip()
        try:
            view = FilesView.open(files_view, url, data_folder)
        except (Refused, GitFailed) as e:
            print(f"::error::Can't read refs/govbot/files: {e}")
            sys.exit(1)
        print(f"🌿 Two-branch mode: refs/govbot/files at {view.tip or '(none yet: the first save makes it)'}, "
              f"{len(view.entries)} files listed, none downloaded")
        import signal  # a cancelled or timed-out job's SIGTERM: unwind, so a flush in progress is undone
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
        two_branch = TwoBranch(data_folder, view, scratch, made_by=made_by, save_script=save_script,
                               save_args=["--state", state, "--view", str(files_view)])

    # Run text extraction
    try:
        stats = process_bills_in_batch(
            data_folder,
            state=state,
            incremental=incremental,
            two_branch=two_branch,
        )

        print(f"\n📊 Text Extraction Complete!")
        print(f"Total bills: {stats['total_bills']}")
        print(f"Processed: {stats['processed']}")
        print(f"Successful: {stats['successful']}")
        print(f"Errors: {stats['errors']}")
        print(f"Unavailable: {stats.get('unavailable', 0)}")
        if stats.get("skipped", 0) > 0:
            print(f"Skipped (already processed): {stats['skipped']}")
        if stats.get("rebuilt_only", 0) > 0:
            print(f"Rebuilt for new settings (substance only, nothing downloaded): {stats['rebuilt_only']}")
            if stats.get("rebuilt_versions_not_held", 0) > 0:
                print(f"  of those, with versions not downloaded yet (the next extract tries once to fetch them): "
                      f"{stats['rebuilt_versions_not_held']}")
        failed_before = stats.get("rebuild_failed_before") or []
        if failed_before:
            print(f"Rebuild failed on an earlier run (old substance kept, not tried again for this token): "
                  f"{len(failed_before)} ({', '.join(failed_before[:10])}{', ...' if len(failed_before) > 10 else ''})")

        unavailable_bills = stats.get("unavailable_bills", [])
        if unavailable_bills:
            unavailable_path = data_folder / ".extraction_unavailable.json"
            try:
                with open(unavailable_path, "w", encoding="utf-8") as f:
                    json.dump(unavailable_bills, f, indent=2)
                print(f"📝 Wrote {len(unavailable_bills)} unavailable bills to {unavailable_path}")
            except Exception as e:
                print(f"⚠️ Could not write {unavailable_path}: {e}")

        if stats["errors"] > 0:
            print(f"⚠️ {stats['errors']} bills had errors during processing")
            print("Failed bills:")
            for f in stats.get("failed_bills", []):
                print(f"  - {f['bill_id']} ({f['error_type']}): {f['error_message']}")
            sys.exit(1)
        else:
            print("✅ All bills processed successfully!")
            sys.exit(0)

    except (StepFailed, Refused, GitFailed) as e:
        print(f"::error::Extraction stopped: {e}")
        sys.exit(1)
    except Exception as e:
        print(f"❌ Error during text extraction: {e}")
        sys.exit(1)


if __name__ == "__main__":
    main(auto_envvar_prefix="TEXT_EXTRACT")
