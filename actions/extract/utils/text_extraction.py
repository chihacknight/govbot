"""
Text extraction orchestrator - coordinates extraction from XML, HTML, and PDF files.

This module imports specialized extractors and provides high-level orchestration functions.
"""

import hashlib
import re
import time
import random
from pathlib import Path
from typing import Dict, Optional
import json
from datetime import datetime

# Import all common functions from common.py
from .two_branch import VERSIONS_NOT_HELD, mark_versions_not_held
from .common import (
    download_with_retry,
    download_bill_text,
    record_failed_bill,
    get_failed_bills_summary,
    get_last_download_error,
    reset_error_tracking,
    rotate_session,
    get_congress_gov_headers,
    fetch_working_proxies,
)

# Import specialized extractors
from .xml_extractor import extract_text_from_xml
from .html_extractor import download_html_content, extract_text_from_html
from .extractor_info import header_lines as extractor_header_lines
from .pdf_extractor import extract_pdf, large_header_line


def create_safe_filename(
    url: str, version_note: str = "", file_extension: str = "xml"
) -> str:
    """
    Create a safe filename from URL and version note.

    Args:
        url: The URL to extract filename from
        version_note: Version note to include in filename
        file_extension: File extension to use (xml, html, pdf, etc.)

    Returns:
        Safe filename
    """
    # Extract filename from URL
    filename = url.split("/")[-1]
    if not filename or "." not in filename:
        filename = f"bill_content.{file_extension}"

    # Clean up version note for filename
    safe_version = re.sub(r"[^\w\s-]", "", version_note).strip()
    safe_version = re.sub(r"[-\s]+", "_", safe_version)

    if safe_version:
        name, ext = filename.rsplit(".", 1)
        filename = f"{name}_{safe_version}.{ext}"

    return cap_filename(filename)


# A file name's limit on every filesystem extract runs on (NAME_MAX), in bytes. The extracted text's name is the
# original's with "_extracted.txt" in place of ".<ext>", so that one is the longer.
NAME_MAX = 255
TEXT_SUFFIX = "_extracted.txt"


def cap_filename(filename: str) -> str:
    """The name as it is if it and its extracted text's name fit in NAME_MAX bytes (so every file already held
    keeps its name); else its stem cut to fit, with '_' and 12 hex digits of the full name's sha256, so two long
    names that share a start stay apart. Same as actions/substance/build.py cap_filename."""
    name, dot, ext = filename.rpartition(".")
    if not dot:
        name, ext = filename, ""
    if len((name + TEXT_SUFFIX).encode("utf-8")) <= NAME_MAX and len(filename.encode("utf-8")) <= NAME_MAX:
        return filename
    tag = "_" + hashlib.sha256(filename.encode("utf-8")).hexdigest()[:12]
    room = NAME_MAX - max(len(TEXT_SUFFIX), len(dot + ext)) - len(tag)
    stem = name.encode("utf-8")[:room].decode("utf-8", "ignore")
    return f"{stem}{tag}{dot}{ext}"


def download_congress_gov_content(url: str) -> bytes:
    """Download content from congress.gov with specialized anti-blocking techniques.

    Returns the body exactly as sent (bytes), so the saved original is the
    server's own file, not a re-encoded copy.
    """
    try:
        # Fetch working proxies for aggressive mode
        fetch_working_proxies()

        # For amendment URLs, try the /text endpoint first
        if "/amendment/" in url and not url.endswith("/text"):
            text_url = url + "/text"
            print(f"   🔄 Trying /text endpoint: {text_url}")

            # Try the /text endpoint first with aggressive mode
            response = download_with_retry(
                text_url, max_retries=5, delay=2.0, use_aggressive_mode=True
            )
            if response:
                return response.content

            print(f"   ⚠️ /text endpoint failed, trying original URL: {url}")

        # Try the enhanced retry function on original URL with aggressive mode
        response = download_with_retry(
            url, max_retries=5, delay=2.0, use_aggressive_mode=True
        )
        if response:
            return response.content

        # If that fails, try a different approach with session warming
        print(f"   🔄 Trying session warming approach for {url}")

        # Warm up the session by visiting the main page first
        session = rotate_session()
        warmup_headers = get_congress_gov_headers()

        try:
            # Visit main page to establish session
            session.get(
                "https://www.congress.gov/",
                headers=warmup_headers,
                timeout=30,
                verify=False,
            )
            time.sleep(random.uniform(2, 4))

            # For amendment URLs, try /text endpoint first
            target_url = url
            if "/amendment/" in url and not url.endswith("/text"):
                target_url = url + "/text"
                print(f"   🔄 Session warming: trying /text endpoint: {target_url}")

            # Now try the target URL
            response = session.get(
                target_url, headers=warmup_headers, timeout=45, verify=False
            )
            if response.status_code == 200:
                return response.content

            # If /text failed, try original URL
            if target_url != url:
                print(f"   🔄 Session warming: trying original URL: {url}")
                response = session.get(
                    url, headers=warmup_headers, timeout=45, verify=False
                )
                if response.status_code == 200:
                    return response.content
        except:
            pass

        # Final fallback: try with curl-like headers
        print(f"   🔄 Trying curl-like approach for {url}")
        curl_headers = {
            "User-Agent": "curl/7.68.0",
            "Accept": "*/*",
            "Connection": "keep-alive",
        }

        session = rotate_session()

        # For amendment URLs, try /text endpoint first
        target_url = url
        if "/amendment/" in url and not url.endswith("/text"):
            target_url = url + "/text"
            print(f"   🔄 Curl fallback: trying /text endpoint: {target_url}")

        response = session.get(
            target_url, headers=curl_headers, timeout=45, verify=False
        )
        if response.status_code == 200:
            return response.content

        # If /text failed, try original URL
        if target_url != url:
            print(f"   🔄 Curl fallback: trying original URL: {url}")
            response = session.get(url, headers=curl_headers, timeout=45, verify=False)
            if response.status_code == 200:
                return response.content

        return None

    except Exception as e:
        print(f"   ❌ Failed to download congress.gov content: {e}")
        return None


# Media type preference order (best to worst)
MEDIA_TYPE_PREFERENCE = [
    "text/xml",  # Best: Structured XML data
    "text/html",  # Good: HTML content
    "application/pdf",  # Acceptable: PDF files
    "text/plain",  # Basic: Plain text
]


def version_candidates(links):
    """The (url, media_type) to try for one versions[]/documents[] entry, best media type first (one candidate per
    type -- first link seen of each type wins, matching the old single-best selection)."""
    candidates = []
    seen_types = set()
    for preferred_type in MEDIA_TYPE_PREFERENCE:
        for link in links:
            media_type = link.get("media_type") or ""  # null in some scrapes (DC's July-2026 archive, B26-0207)
            url = link.get("url")
            if not url or preferred_type in seen_types:
                continue
            if preferred_type in media_type.lower():
                candidates.append((url, media_type))
                seen_types.add(preferred_type)
                break
    return candidates


def candidate_paths(url: str, media_type: str, item_note: str, files_dir: Path, array_name: str = "versions"):
    """(file_extension, filename, text_filename, target_dir) where a candidate is saved. Each versions[]/documents[]
    entry has its own URL, so an existing file here is a direct, correct signal that we already have this exact
    document -- unlike inferring "did anything change" from the bill's actions[] (e.g. a vote), which says nothing
    about whether a new document actually exists."""
    file_extension = (
        "xml"
        if "xml" in media_type.lower()
        else "html" if "html" in media_type.lower() else "pdf"
    )
    filename = create_safe_filename(url, item_note, file_extension)
    # Handle both lowercase and uppercase extensions (e.g., .html vs .HTM)
    if filename.endswith(f".{file_extension}"):
        text_filename = filename.replace(f".{file_extension}", "_extracted.txt")
    elif filename.endswith(f".{file_extension.upper()}"):
        text_filename = filename.replace(f".{file_extension.upper()}", "_extracted.txt")
    else:
        # Fallback: just append _extracted.txt
        text_filename = filename.rsplit(".", 1)[0] + "_extracted.txt"
    # Documents (e.g. amendments) live in a separate subfolder; versions in the main files directory
    target_dir = files_dir / "documents" if array_name == "documents" else files_dir
    return file_extension, filename, text_filename, target_dir


def versions_not_held(metadata_file: Path, files_dir: Path) -> list:
    """The notes of the bill's versions[] extract would download but holds no copy of: none of its candidates has
    both its file and its extracted text in files_dir (the test extract itself makes before downloading). A version
    whose only link is text/plain is left out: extract doesn't download that type. So is a version extract tried
    and failed on (a link in _processing.text_extraction_version_failures): it has its own 15-day retry, as an
    unavailable bill does, and an image-only PDF kept without text would otherwise be fetched again every token."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        metadata = json.load(f)
    failed = (metadata.get("_processing") or {}).get(VERSION_FAILURES) or {}
    missing = []
    for item in metadata.get("versions") or []:
        # a text/plain link alone isn't one extract downloads: marking it would send the bill down the full path for nothing
        candidates = [c for c in version_candidates(item.get("links") or []) if "text/plain" not in c[1].lower()]
        held = False
        for url, media_type in candidates:
            _, filename, text_filename, target_dir = candidate_paths(url, media_type, item.get("note", ""), files_dir)
            if (target_dir / filename).exists() and (target_dir / text_filename).exists():
                held = True
                break
        if candidates and not held and not any(url in failed for url, _ in candidates):
            missing.append(item.get("note", ""))
    return missing


def extract_bill_text_from_metadata(metadata_file: Path, files_dir: Path, version_failures: Optional[dict] = None):
    """
    Extract bill text for a single bill from its metadata.json file.

    Args:
        metadata_file: Path to metadata.json file
        files_dir: Path to files/ directory for this bill
        version_failures: if given, filled with {url: {"version": note, "reason": code}} for every link of a
            version that ended with no text, each with its own content-shaped reason (download_failed,
            no_text_layer, parsing_failed, placeholder_only). A save error is ours, not the link's: not listed.
            The caller records them when the bill succeeds on another version (update_text_extraction_timestamp).

    Returns:
        (success, unavailable_reason) tuple.
        - success: True if any document was extracted.
        - unavailable_reason: when success is False, a short string
          ("download_failed", "no_text_layer", "placeholder_only", or a
          combination) if every failure was content-shaped (dead link,
          unparseable document, JS-only placeholder) -- i.e. the kind of
          failure that's about the source document, not our own system,
          and safe to mark as durably unavailable rather than retried
          every run. None if any failure was a local "save" error (a real
          bug in our own write path, not the document's fault) or an
          unhandled exception -- those should keep counting as real
          errors, not get silently parked.
    """
    had_save_error = False
    content_failure_reasons = set()

    try:
        # Load metadata
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)

        # Extract bill ID for error tracking
        bill_id = metadata.get("identifier", "unknown")
        if not bill_id or bill_id == "unknown":
            # Try to extract from file path as fallback
            bill_id = metadata_file.parent.name

        # Process only versions array (primary bill text)
        # Skip documents array (contains amendments/supporting materials that often fail to download)
        arrays_to_process = []

        # Add versions array (contains actual bill text)
        versions = metadata.get("versions", [])
        if versions:
            arrays_to_process.append(("versions", versions))

        if not arrays_to_process:
            # This is normal - not all bills have full text available
            return True, None  # Don't count as error

        success_count = 0

        for array_name, items in arrays_to_process:
            priority = "🟢 PRIMARY" if array_name == "versions" else "🟡 SUPPORTING"
            print(f"   📋 Processing {array_name} array... ({priority})")

            for item in items:
                item_note = item.get("note", "")
                links = item.get("links", [])

                if not links:
                    continue  # Skip items without links

                candidates = version_candidates(links)
                if not candidates:
                    continue  # Skip if no suitable link found

                extracted_successfully = False
                saw_placeholder_html = False
                tried = {}  # url -> the content-shaped reason this version's link gave no text

                for url, media_type in candidates:
                    # Where this specific version/document would be saved, computed *before* touching the network
                    # (candidate_paths: an existing file there means we already have this exact document)
                    file_extension, filename, text_filename, target_dir = candidate_paths(
                        url, media_type, item_note, files_dir, array_name)
                    content_file = target_dir / filename
                    text_file = target_dir / text_filename

                    if content_file.exists() and text_file.exists():
                        print(
                            f"   ⏭️  Already have {array_name} '{item_note}' "
                            f"({filename}) — skipping"
                        )
                        success_count += 1
                        extracted_successfully = True
                        break

                    target_dir.mkdir(parents=True, exist_ok=True)
                    print(f"   📥 Downloading: {url} (type: {media_type})")

                    # Download content based on media type
                    content = None
                    is_binary_content = False
                    has_visual_markup = False
                    pdf_tool = None
                    pdf_large = None

                    if "xml" in media_type.lower():
                        content = download_bill_text(url)
                        is_binary_content = True
                    elif "html" in media_type.lower():
                        content = download_html_content(
                            url, download_with_retry, download_congress_gov_content
                        )
                        is_binary_content = True
                    elif "pdf" in media_type.lower():
                        pdf_result = extract_pdf(url, download_with_retry)
                        if pdf_result:
                            content = pdf_result["raw_bytes"]
                            is_binary_content = True
                            has_visual_markup = pdf_result["has_visual_markup"]
                            if has_visual_markup:
                                print(
                                    f"   🔍 Detected likely redline/strikethrough markup -- "
                                    f"flagged for full-fidelity review"
                                )
                            extracted_text = pdf_result["text"]
                            pdf_tool = pdf_result["tool"]
                            pdf_large = pdf_result["large"]
                    else:
                        print(f"   ⚠️ Unsupported media type: {media_type}")
                        continue

                    if not content:
                        print(f"   ❌ Failed to download: {url}")
                        error_message = (
                            get_last_download_error()
                            or f"Failed to download content from {media_type}"
                        )
                        record_failed_bill(
                            bill_id=bill_id,
                            error_type="download",
                            error_message=error_message,
                            url=url,
                            metadata_file=str(metadata_file),
                            additional_info={
                                "media_type": media_type,
                                "item_note": item_note,
                            },
                        )
                        content_failure_reasons.add("download_failed")
                        tried[url] = "download_failed"
                        continue

                    if "pdf" in media_type.lower() and not extracted_text:
                        # Downloaded a genuine PDF, but no library could pull
                        # text out of it -- almost always a scanned/image-only
                        # PDF with no text layer, which none of pdfplumber /
                        # PyPDF2 / PyMuPDF can OCR. Distinct from a download
                        # failure: the document exists and was fetched fine.
                        print(f"   ❌ PDF has no extractable text: {url}")
                        # Keep the original anyway, byte for byte (originals are preservation, and a later
                        # reader may OCR it): with no _extracted.txt beside it, it's never taken for a version
                        # we have, so the next try downloads it again. Not one over MAX_ORIGINAL_BYTES: GitHub
                        # refuses a file of 100 MiB or more, and the files push would then fail every night
                        if len(content) > MAX_ORIGINAL_BYTES:
                            print(f"::warning::Not keeping the PDF without text {content_file} ({len(content)} bytes): "
                                  f"over {MAX_ORIGINAL_BYTES} bytes, too large for the files push")
                        else:
                            print(f"   💾 Saving the PDF without text to: {content_file}")
                            try:
                                with open(content_file, "wb") as f:
                                    f.write(content)
                            except Exception as e:
                                print(f"   ❌ Error saving PDF: {e}")
                                had_save_error = True
                                continue
                        record_failed_bill(
                            bill_id=bill_id,
                            error_type="parsing",
                            error_message="PDF downloaded but no text layer found (likely scanned/image-only)",
                            url=url,
                            metadata_file=str(metadata_file),
                            additional_info={
                                "media_type": media_type,
                                "item_note": item_note,
                            },
                        )
                        content_failure_reasons.add("no_text_layer")
                        tried[url] = "no_text_layer"
                        continue

                    print(f"   📄 Downloaded {len(content)} {'bytes' if is_binary_content else 'characters'}")

                    # Extract text based on content type. One clean read per
                    # document -- no section-splitting, since arbitrary
                    # formatting-based splits don't reliably capture anything
                    # meaningful across 56 states' differing bill formats, and
                    # duplicating the full text under both a "sections" and a
                    # "raw text" view was actively confusing for anything
                    # reading the output (human or AI).
                    extracted_data = None
                    if "xml" in media_type.lower():
                        extracted_data = extract_text_from_xml(content)
                    elif "html" in media_type.lower():
                        extracted_data = extract_text_from_html(content)
                    elif "pdf" in media_type.lower():
                        extracted_data = {
                            "title": "",
                            "official_title": "",
                            "raw_text": extracted_text,
                        }
                    else:
                        extracted_data = {
                            "raw_text": content,
                            "title": "",
                            "official_title": "",
                        }

                    if "error" in extracted_data:
                        print(f"   ❌ Failed to parse content: {extracted_data['error']}")
                        record_failed_bill(
                            bill_id=bill_id,
                            error_type="parsing",
                            error_message=extracted_data["error"],
                            url=url,
                            metadata_file=str(metadata_file),
                            additional_info={
                                "media_type": media_type,
                                "item_note": item_note,
                            },
                        )
                        content_failure_reasons.add("parsing_failed")
                        tried[url] = "parsing_failed"
                        continue

                    if "html" in media_type.lower() and extracted_data.get(
                        "is_placeholder"
                    ):
                        # A client-side-rendering loading shell, not real
                        # bill content (see is_placeholder_html) -- try the
                        # next-preferred media type instead of trusting it.
                        print(
                            f"   ⚠️ HTML looks like a JS-rendered placeholder "
                            f"(no real content) -- falling back to next media type"
                        )
                        saw_placeholder_html = True
                        tried[url] = "placeholder_only"
                        continue

                    # Save the original exactly as the server sent it -- bytes
                    # for PDF, XML and HTML alike. (XML/HTML used to be saved
                    # from response.text, re-encoded; that mangled DE/WA/WV.)
                    print(f"   💾 Saving {file_extension.upper()} to: {content_file}")
                    try:
                        if is_binary_content:
                            with open(content_file, "wb") as f:
                                f.write(content)
                        else:
                            with open(content_file, "w", encoding="utf-8") as f:
                                f.write(content)
                        print(f"   ✅ {file_extension.upper()} saved successfully")
                    except Exception as e:
                        print(f"   ❌ Error saving {file_extension.upper()}: {e}")
                        had_save_error = True
                        continue

                    # Save extracted text -- a single clean read, no artificial
                    # section-splitting.
                    print(f"   💾 Saving extracted text to: {text_file}")
                    try:
                        with open(text_file, "w", encoding="utf-8") as f:
                            f.write(f"Title: {extracted_data.get('title', 'N/A')}\n")
                            f.write(
                                f"Official Title: {extracted_data.get('official_title', 'N/A')}\n"
                            )
                            f.write(f"Source: {array_name} - {item_note}\n")
                            f.write(f"Media Type: {media_type}\n")
                            # Which tool read this text, and its version, so it can be
                            # re-run and checked. Texts saved before this don't say.
                            f.write(extractor_header_lines(media_type, pdf_tool))
                            if pdf_large:
                                f.write(large_header_line(pdf_large))
                            if has_visual_markup:
                                f.write(
                                    "Visual Markup Detected: true -- this document likely "
                                    "contains redline (strikethrough/underline) formatting; "
                                    "plain text extraction may not faithfully represent what "
                                    "the bill changes. See the saved original file.\n"
                                )
                            f.write("\n" + "=" * 80 + "\n\n")
                            f.write(extracted_data.get("raw_text", ""))
                        print(f"   ✅ Text saved successfully")
                    except Exception as e:
                        print(f"   ❌ Error saving text: {e}")
                        record_failed_bill(
                            bill_id=bill_id,
                            error_type="save",
                            error_message=f"Failed to save extracted text: {e}",
                            url=url,
                            metadata_file=str(metadata_file),
                            additional_info={
                                "media_type": media_type,
                                "item_note": item_note,
                                "text_filename": text_filename,
                            },
                        )
                        had_save_error = True
                        continue

                    success_count += 1
                    extracted_successfully = True
                    print(f"   ✅ Extracted text for {array_name}: {item_note}")
                    break

                if not extracted_successfully and saw_placeholder_html:
                    # Every candidate either was a placeholder shell or
                    # failed outright, and at least one placeholder was
                    # seen -- record this distinctly so it doesn't look
                    # like an ordinary download/parse failure.
                    record_failed_bill(
                        bill_id=bill_id,
                        error_type="placeholder_html",
                        error_message=(
                            "All HTML candidates were JS-rendered placeholder "
                            "shells with no usable fallback media type"
                        ),
                        url=candidates[0][0],
                        metadata_file=str(metadata_file),
                        additional_info={"item_note": item_note},
                    )
                    content_failure_reasons.add("placeholder_only")
                if not extracted_successfully and version_failures is not None:
                    for url, reason in tried.items():
                        version_failures[url] = {"version": item_note, "reason": reason}

        if success_count > 0:
            return True, None
        if had_save_error:
            # A real bug in our own write path, not the source document's
            # fault -- don't mark this bill as durably unavailable, let it
            # keep counting as a genuine error so it gets noticed and retried.
            return False, None
        return False, "+".join(sorted(content_failure_reasons)) or "no_versions_found"

    except Exception as e:
        print(f"   ❌ Error processing {metadata_file}: {e}")
        return False, None


def process_bills_in_batch(
    processed_folder: Path,
    batch_size: int = 100,
    state: str = "unknown",
    incremental: bool = False,
    two_branch=None,
) -> Dict[str, int]:
    """
    Process bills in batches for text extraction.

    Args:
        processed_folder: Path to the processed data folder
        batch_size: Number of bills to process in each batch
        state: State identifier for error reports (optional)
        two_branch: a utils.two_branch.TwoBranch for a fresh repo (originals in refs/govbot/files, never on
            main); None for a repo in the old layout (files/ on main), handled as before

    Returns:
        Dictionary with processing statistics
    """
    # Reset error tracking for this run
    reset_error_tracking()

    # Find all metadata.json files
    metadata_files = list(processed_folder.rglob("metadata.json"))

    total_bills = len(metadata_files)
    processed_count = 0
    success_count = 0
    error_count = 0
    skipped_count = 0
    rebuilt_count = 0  # two-branch mode: rebuilt only, for a changed rebuild token (utils/two_branch.py)
    not_held_count = 0  # of those, bills with versions files doesn't hold: marked for the next extract
    not_held_bills = set()  # ...which, so a bill whose rebuild then fails isn't counted
    rebuilds = []  # ...collected in the loop and rebuilt after it, so they can't hold up new and changed bills
    rebuild_failed_before = []  # bills whose rebuild failed under this token on an earlier run (not tried again)
    failed_bills_rebuild = []  # bills a rebuild couldn't read (an error tonight; tried again next run)
    unavailable_count = 0

    print(f"📊 Found {total_bills} bills to process for text extraction")

    if incremental:
        print("🔄 Incremental mode enabled - checking for already processed bills")

    # Process in batches
    for i in range(0, total_bills, batch_size):
        batch = metadata_files[i : i + batch_size]
        batch_num = (i // batch_size) + 1
        total_batches = (total_bills + batch_size - 1) // batch_size

        print(f"\n🔄 Processing batch {batch_num}/{total_batches} ({len(batch)} bills)")

        for metadata_file in batch:
            try:
                # Check if we should skip this bill in incremental mode
                if incremental and should_skip_bill_for_text_extraction(metadata_file, two_branch=two_branch is not None):
                    if two_branch is not None and two_branch.needs_rebuild(metadata_file):
                        rebuilds.append(metadata_file)  # rebuilt after the loop
                        continue
                    if two_branch is not None and two_branch.rebuild_failed_before(metadata_file):
                        rebuild_failed_before.append(metadata_file.parent.name)
                        two_branch.marked_before(metadata_file)  # counts towards the marks a token may have
                    skipped_count += 1
                    processed_count += 1
                    continue

                # Get the files directory for this bill (two-branch mode: a scratch copy of its files/ in
                # refs/govbot/files; nothing is ever written under main's bill folder but metadata.json)
                # Two-branch mode writes the stamp later, at the flush, but it says when the bill was
                # handled: a newer version format pushes meanwhile must still look newer than the stamp
                handled_at = datetime.utcnow().isoformat() + "Z"
                # ...and which version of the bill it was: the skip check compares versions, not clocks (a
                # version pushed after our checkout can carry an earlier time than handled_at)
                from_logs = logs_update_of(metadata_file) if two_branch is not None else None
                from_content = content_update_of(metadata_file) if two_branch is not None else None
                if two_branch is not None:
                    files_dir = two_branch.files_dir(metadata_file)
                else:
                    files_dir = metadata_file.parent / "files"
                    files_dir.mkdir(parents=True, exist_ok=True)

                # Extract text for this bill
                failed_versions = {}  # a version that got no text while another did: recorded with the stamp
                success, unavailable_reason = extract_bill_text_from_metadata(
                    metadata_file, files_dir, failed_versions
                )

                stamp = None  # two-branch mode: written in the flush that builds the bill's substance.jsonl
                if success:
                    success_count += 1
                    # Update processing timestamp
                    if failed_versions:
                        print(f"   📌 {len(failed_versions)} link(s) of a version got no text "
                              f"({', '.join(sorted({r['reason'] for r in failed_versions.values()}))}): recorded, "
                              f"tried again in {VERSION_RETRY_DAYS} days or when the bill changes")
                    if two_branch is not None:
                        stamp = lambda mf=metadata_file, at=handled_at, v=from_logs, c=from_content, fv=failed_versions: update_text_extraction_timestamp(mf, at, v, c, fv)
                    else:
                        update_text_extraction_timestamp(metadata_file, version_failures=failed_versions)
                elif unavailable_reason:
                    # A content-shaped failure (dead link, no text layer,
                    # JS-only placeholder) -- durably mark it so future runs
                    # stop retrying every cycle, without silently hiding it:
                    # tracked separately from real errors and re-checked
                    # periodically in case the source document changes.
                    unavailable_count += 1
                    if two_branch is not None:
                        stamp = lambda mf=metadata_file, why=unavailable_reason, at=handled_at, v=from_logs, c=from_content: mark_bill_unavailable(mf, why, at, v, c)
                    else:
                        mark_bill_unavailable(metadata_file, unavailable_reason)
                else:
                    error_count += 1

                if two_branch is not None:
                    two_branch.done(metadata_file, stamp=stamp)

                processed_count += 1

                # Progress indicator
                if processed_count % 10 == 0:
                    print(f"   Processed {processed_count}/{total_bills} bills...")

            except Exception as e:
                if two_branch is not None:
                    if isinstance(e, (two_branch_errors())):
                        raise  # the builder, a save or refs/govbot/files failed: stop, don't go on to the next bill
                    two_branch.dropped(metadata_file)
                print(f"❌ Error processing {metadata_file}: {e}")
                error_count += 1
                processed_count += 1

        print(
            f"✅ Batch {batch_num} complete. Success: {success_count}, Errors: {error_count}, "
            f"Unavailable: {unavailable_count}, Skipped: {skipped_count}"
            + (f", Rebuilds waiting for the end of the run: {len(rebuilds)}" if rebuilds else "")
        )

    if two_branch is not None and rebuilds:
        # Our settings or builder changed (the rebuild token), these bills didn't: build their substance.jsonl again
        # from their originals on `files`, after the new and changed bills are flushed (the action's last step
        # saves them, whatever happens here). Nothing is downloaded or retried (an unavailable bill stays marked)
        # and their extraction stamps stay as they are; the flush records the token. A batch the builder fails on
        # is built again bill by bill, and a bill that still fails is left out (two_branch.TwoBranch.flush).
        two_branch.flush()
        two_branch.isolate = True
        print(f"\n🔁 Rebuilding {len(rebuilds)} bill(s) for new substance settings (nothing downloaded)")
        for metadata_file in rebuilds:
            try:
                print(f"   🔁 {metadata_file.parent.name}: substance settings changed "
                      f"({two_branch.token_for(metadata_file) or 'no token'}) - rebuilding its substance only")
                files_dir = two_branch.files_dir(metadata_file)
                stamp = None
                if not unavailable(metadata_file):  # an unavailable bill has its own recheck
                    missing = versions_not_held(metadata_file, files_dir)
                    if missing:
                        print(f"   📌 {metadata_file.parent.name}: {len(missing)} version(s) not downloaded yet "
                              f"({', '.join(missing[:3])}{', ...' if len(missing) > 3 else ''}) - "
                              "the next extract tries once to fetch them")
                        stamp = lambda mf=metadata_file: mark_versions_not_held(mf)
                        not_held_bills.add(two_branch.rel(metadata_file))
                two_branch.done(metadata_file, stamp=stamp)
                rebuilt_count += 1
                processed_count += 1
            except Exception as e:
                if isinstance(e, two_branch_errors()):
                    raise  # the builder, a save or refs/govbot/files failed: stop
                # one bill that can't be read: an error tonight, nothing of it recorded, and the rest go on
                two_branch.dropped(metadata_file)
                print(f"❌ Error rebuilding {metadata_file}: {e}")
                error_count += 1
                processed_count += 1
                failed_bills_rebuild.append({"bill_id": metadata_file.parent.name, "error_type": "rebuild",
                                             "error_message": f"{type(e).__name__}: {e}"[-500:]})
        not_held_count = len(not_held_bills)
        print(f"✅ Rebuilt for new settings: {rebuilt_count}"
              + (f" ({not_held_count} with versions to fetch next run)" if not_held_count else ""))

    if two_branch is not None:
        two_branch.finish()

    failed_summary = get_failed_bills_summary()
    failed_bills = [
        {"bill_id": r["bill_id"], "error_type": r["error_type"], "error_message": r["error_message"]}
        for category in ("failed_downloads", "failed_parsing", "failed_saves")
        for r in failed_summary[category]
    ]
    failed_bills += failed_bills_rebuild
    for bill, why in (two_branch.rebuild_failed if two_branch is not None else []):
        # an error tonight; marked, so not tried again for this token (it shows as "rebuild failed earlier" after)
        error_count += 1
        rebuilt_count -= 1
        if bill in not_held_bills:  # its not-held mark went with its stamp: not counted
            not_held_count -= 1
        failed_bills.append({"bill_id": bill.rsplit("/", 1)[-1], "error_type": "rebuild", "error_message": why[-500:]})

    return {
        "total_bills": total_bills,
        "processed": processed_count,
        "successful": success_count,
        "errors": error_count,
        "unavailable": unavailable_count,
        "skipped": skipped_count,
        "rebuilt_only": rebuilt_count,
        "rebuilt_versions_not_held": not_held_count,
        "rebuild_failed_before": rebuild_failed_before,
        "failed_bills": failed_bills,
    }


if __name__ == "__main__":
    import sys

    if len(sys.argv) != 2:
        print("Usage: python text_extraction.py <processed_folder_path>")
        sys.exit(1)

    processed_folder = Path(sys.argv[1])
    if not processed_folder.exists():
        print(f"❌ Folder does not exist: {processed_folder}")
        sys.exit(1)

    print("🚀 Starting bill text extraction...")
    stats = process_bills_in_batch(processed_folder)

    print(f"\n📊 Extraction Complete!")
    print(f"Total bills: {stats['total_bills']}")
    print(f"Processed: {stats['processed']}")
    print(f"Successful: {stats['successful']}")
    print(f"Errors: {stats['errors']}")
    if stats.get("skipped", 0) > 0:
        print(f"Skipped (already processed): {stats['skipped']}")


def two_branch_errors():
    from .two_branch import StepFailed
    from .files_branch import GitFailed, Refused
    return (StepFailed, Refused, GitFailed)


def unavailable(metadata_file: Path) -> bool:
    """The bill is marked durably unavailable (text_extraction_unavailable)."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        return bool((json.load(f).get("_processing") or {}).get("text_extraction_unavailable"))


def should_skip_bill_for_text_extraction(metadata_file: Path, two_branch: bool = False) -> bool:
    """
    Check if a bill should be skipped for text extraction in incremental mode.

    Args:
        metadata_file: Path to the metadata.json file
        two_branch: a fresh repo: main has no files/, so "already extracted" is "has a substance.jsonl"

    Returns:
        True if the bill should be skipped, False otherwise
    """
    try:
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)

        bill_id = metadata.get("identifier", metadata_file.parent.name)

        processing_info = metadata.get("_processing", {})
        logs_timestamp = processing_info.get("logs_latest_update")
        # Two-branch mode: format's second stamp, bumped when a field the substance builder reads changes
        # without a new action (actions/format/handlers/bill.py, CONTENT_FIELDS). Compared like the logs
        # version, but missing counts as "": a bill format never stamped, extracted before this stamp existed,
        # isn't rebuilt for it.
        content_version = processing_info.get("content_latest_update") or ""

        # Bills durably marked unavailable (dead link, no text layer, JS-only
        # placeholder) skip the normal per-run retry, but not forever: if the
        # source document has genuinely changed since we last checked (the
        # scraper bumped logs_latest_update), or it's been more than 15 days
        # since we last confirmed it's unavailable, give it another try --
        # cheap insurance against a silently-fixed document (e.g. the state
        # replaces a bad scan) that would otherwise never get picked up again.
        unavailable_info = processing_info.get("text_extraction_unavailable")
        if unavailable_info:
            checked_at = unavailable_info.get("checked_at")
            checked_version = unavailable_info.get("from_logs_update")
            if two_branch and content_version != (unavailable_info.get("from_content_update") or ""):
                print(f"   🔍 {bill_id}: Bill's data changed with no new action since marked unavailable - processing")
                return False
            if two_branch and checked_version is not None:
                # the version checked is recorded: compare versions, not clocks
                if (logs_timestamp or "") != checked_version:
                    print(f"   🔍 {bill_id}: Bill updated since marked unavailable - processing")
                    return False
            elif logs_timestamp and checked_at and logs_timestamp > checked_at:
                print(f"   🔍 {bill_id}: Bill updated since marked unavailable - processing")
                return False
            if checked_at:
                days_since_check = (
                    datetime.utcnow() - datetime.fromisoformat(checked_at.rstrip("Z"))
                ).days
                if days_since_check < 15:
                    print(
                        f"   ⏭️  {bill_id}: Marked unavailable "
                        f"({unavailable_info.get('reason')}, checked {days_since_check}d ago) - skipping"
                    )
                    return True
                print(f"   🔍 {bill_id}: Unavailable check is {days_since_check}d old - rechecking")
                return False

        # Check if text has already been extracted
        text_extraction_timestamp = processing_info.get("text_extraction_latest_update")

        if not text_extraction_timestamp:
            # No text extraction timestamp - needs processing
            print(f"   🔍 {bill_id}: No extraction timestamp - processing")
            return False

        # Check if the bill has been updated since last text extraction. Two-branch mode records the version
        # extracted (text_extraction_from_logs_update) and compares versions; bills extracted before that keep
        # the clock rule.
        extracted_version = processing_info.get("text_extraction_from_logs_update")
        if two_branch and extracted_version is not None:
            if (logs_timestamp or "") != extracted_version:
                print(f"   🔍 {bill_id}: Bill updated since last extraction - processing")
                return False
        elif logs_timestamp and logs_timestamp > text_extraction_timestamp:
            # Bill has been updated since last text extraction - needs processing
            print(f"   🔍 {bill_id}: Bill updated since last extraction - processing")
            return False
        if two_branch and processing_info.get("text_extraction_from_content_update") == VERSIONS_NOT_HELD:
            print(f"   🔍 {bill_id}: Versions not downloaded yet (found by a substance rebuild) - processing")
            return False
        if two_branch and content_version != (processing_info.get("text_extraction_from_content_update") or ""):
            print(f"   🔍 {bill_id}: Bill's data changed with no new action since last extraction - processing")
            return False
        # Versions that got no text while another did (text_extraction_version_failures): the stamps above say the
        # bill is done, so it isn't tried every night; like an unavailable bill, it's tried again once the oldest
        # record is VERSION_RETRY_DAYS old (sooner if the bill changes: the checks above)
        failed = processing_info.get(VERSION_FAILURES) or {}
        failed_note = ""
        if failed:
            days = version_failures_age(failed)
            if days is None or days >= VERSION_RETRY_DAYS:
                print(f"   🔍 {bill_id}: {len(failed)} version link(s) got no text "
                      f"{'at an unreadable time' if days is None else f'{days}d ago'} - retrying")
                return False
            failed_note = f" ({len(failed)} version link(s) got no text {days}d ago; tried again at {VERSION_RETRY_DAYS}d)"

        if two_branch:
            # The bill's substance.jsonl is built from its files/ on `files` after each extraction, so it
            # standing on main means this bill's last extraction was saved there
            if not (metadata_file.parent / "substance.jsonl").exists():
                print(f"   🔍 {bill_id}: No substance.jsonl - processing")
                return False
            print(f"   ⏭️  {bill_id}: Already extracted - skipping{failed_note}")
            return True

        # Check if any extracted text files exist
        files_dir = metadata_file.parent / "files"
        if not files_dir.exists():
            # No files directory - needs processing
            print(f"   🔍 {bill_id}: Files directory doesn't exist - processing")
            return False

        # Check if any _extracted.txt files exist
        extracted_files = list(files_dir.rglob("*_extracted.txt"))

        if not extracted_files:
            # No extracted text files - needs processing
            print(f"   🔍 {bill_id}: No extracted text files found - processing")
            return False

        # All checks passed - can skip this bill
        print(f"   ⏭️  {bill_id}: Already extracted - skipping{failed_note}")
        return True

    except Exception as e:
        print(f"   ⚠️ Error checking incremental status for {metadata_file}: {e}")
        # If we can't determine status, process it to be safe
        return False


NOT_READ = object()  # old layout: no version recorded

# metadata.json _processing: {url: {"version": note, "reason": code, "checked_at": time}} for each link of a version
# that got no text on the bill's last successful extraction (another version did). Keyed by the link's URL, not the
# version's note: a scraper that relabels a note ("HB 24-10" to "HB 24-10 D1") leaves the URL, the thing that was
# fetched, as it was; a new URL is a new document, not yet tried. Written with text_extraction_latest_update (the
# same checked_at) and replaced by every successful extraction, so a version that now has text drops out.
VERSION_FAILURES = "text_extraction_version_failures"
VERSION_RETRY_DAYS = 15  # the same wait as a bill marked unavailable
# The largest original extract keeps, in bytes: GitHub refuses a file of 100 MiB or more in a push. Applies to an
# image-only PDF kept without text (only that save checks it for now; a later change may put one rule on every save).
MAX_ORIGINAL_BYTES = 95 * 1024 * 1024


def _utc_naive(t: str) -> datetime:
    """An ISO time as a naive UTC datetime: "Z", an offset ("+00:00", "-06:00") or none (taken as UTC)."""
    d = datetime.fromisoformat(t[:-1] + "+00:00" if t.endswith("Z") else t)
    return d if d.tzinfo is None else (d - d.utcoffset()).replace(tzinfo=None)


def version_failures_age(failed: dict) -> Optional[int]:
    """Days since the oldest record was checked; None if one's time can't be read (retried, to be safe)."""
    try:
        oldest = min(_utc_naive(r["checked_at"]) for r in failed.values())
    except (TypeError, KeyError, ValueError, AttributeError):
        return None
    return (datetime.utcnow() - oldest).days


def logs_update_of(metadata_file: Path) -> Optional[str]:
    """The bill's logs_latest_update as the checkout has it now (None if it has none)."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        return (json.load(f).get("_processing") or {}).get("logs_latest_update")


def content_update_of(metadata_file: Path) -> Optional[str]:
    """The bill's content_latest_update as the checkout has it now (None if it has none)."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        return (json.load(f).get("_processing") or {}).get("content_latest_update")


def update_text_extraction_timestamp(metadata_file: Path, at: Optional[str] = None, from_logs=NOT_READ,
                                     from_content=None, version_failures: Optional[dict] = None) -> None:
    """
    Update the text extraction timestamp in the metadata file.

    Args:
        metadata_file: Path to the metadata.json file
        at: the time the bill was handled (two-branch mode writes the stamp later); default now
        from_logs: two-branch mode: the logs_latest_update of the version extracted, kept as
            text_extraction_from_logs_update ("" if that version had none: a version logged later differs).
            A successful extraction also clears an earlier unavailable mark.
        from_content: two-branch mode: the content_latest_update of that version, kept as
            text_extraction_from_content_update ("" if it had none). Only with from_logs.
        version_failures: {url: {"version", "reason"}} of the links of versions that got no text this time
            (extract_bill_text_from_metadata), kept as text_extraction_version_failures with checked_at = this
            stamp's time; none removes an earlier record (every version tried got its text).
    """
    try:
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)

        # Add or update the text extraction timestamp
        if "_processing" not in metadata:
            metadata["_processing"] = {}

        at = at or datetime.utcnow().isoformat() + "Z"
        metadata["_processing"]["text_extraction_latest_update"] = at
        if version_failures:
            metadata["_processing"][VERSION_FAILURES] = {
                url: {**r, "checked_at": at} for url, r in sorted(version_failures.items())}
        else:
            metadata["_processing"].pop(VERSION_FAILURES, None)
        if from_logs is not NOT_READ:
            metadata["_processing"]["text_extraction_from_logs_update"] = from_logs or ""
            metadata["_processing"]["text_extraction_from_content_update"] = from_content or ""
            metadata["_processing"].pop("text_extraction_unavailable", None)  # the text is there now

        # Write back to file
        with open(metadata_file, "w", encoding="utf-8") as f:
            json.dump(metadata, f, indent=2)

    except Exception as e:
        print(f"   ⚠️ Error updating text extraction timestamp for {metadata_file}: {e}")


def mark_bill_unavailable(metadata_file: Path, reason: str, at: Optional[str] = None, from_logs=NOT_READ,
                          from_content=None) -> None:
    """
    Record that this bill's text is durably unavailable for a content-shaped
    reason (dead link, no text layer, JS-only placeholder) -- not a bug in
    our own pipeline. See should_skip_bill_for_text_extraction for how this
    gets honored (skipped for 15 days, or immediately re-tried if the bill's
    own data changes in the meantime).
    """
    try:
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)

        if "_processing" not in metadata:
            metadata["_processing"] = {}

        metadata["_processing"]["text_extraction_unavailable"] = {
            "reason": reason,
            "checked_at": at or datetime.utcnow().isoformat() + "Z",
        }
        if from_logs is not NOT_READ:  # two-branch mode: the version checked ("" if it had no logs time)
            metadata["_processing"]["text_extraction_unavailable"]["from_logs_update"] = from_logs or ""
            metadata["_processing"]["text_extraction_unavailable"]["from_content_update"] = from_content or ""
        # every version got no text this time: the bill's mark says so, and an earlier per-version record is older
        metadata["_processing"].pop(VERSION_FAILURES, None)

        with open(metadata_file, "w", encoding="utf-8") as f:
            json.dump(metadata, f, indent=2)

    except Exception as e:
        print(f"   ⚠️ Error marking bill unavailable for {metadata_file}: {e}")
