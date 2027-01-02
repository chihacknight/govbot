"""
Common utilities for text extraction - simplified version.

This module provides basic download, retry, and error tracking functionality
without aggressive anti-blocking techniques.
"""

import mmap
import requests
import tempfile
import time
import random
from pathlib import Path
from typing import Dict, Optional
import json
from datetime import datetime
from requests.adapters import HTTPAdapter
from urllib3.util.retry import Retry
import urllib3

from . import too_big

# Disable SSL warnings
urllib3.disable_warnings(urllib3.exceptions.InsecureRequestWarning)

# Create a single session with retry strategy
session = requests.Session()
retry_strategy = Retry(
    total=3,
    backoff_factor=1,
    status_forcelist=[429, 500, 502, 503, 504],
)
adapter = HTTPAdapter(max_retries=retry_strategy)
session.mount("http://", adapter)
session.mount("https://", adapter)

# Global error tracking
failed_bills_tracker = {
    "failed_downloads": [],
    "failed_parsing": [],
    "failed_saves": [],
    "too_big": [],
    "total_failed": 0,
}

# The real underlying exception from the most recent download_with_retry() call
# that exhausted its retries -- download_with_retry only ever returns None on
# failure, discarding the actual requests.exceptions.RequestException string
# (e.g. "403 Client Error: Forbidden for url: ..."), so callers that only see
# None have no way to report anything more specific than "download failed".
_last_download_error: Optional[str] = None


def get_last_download_error() -> Optional[str]:
    """Real error from the most recent failed download_with_retry() call, if any."""
    return _last_download_error


_last_download_too_big: Optional[int] = None


def get_last_download_too_big() -> Optional[int]:
    """The bytes seen when the most recent download was stopped for being over too_big.MAX_DOWNLOAD, else None."""
    return _last_download_too_big


def forget_last_download():
    """Before a download: no earlier one's error or size is taken for its own."""
    global _last_download_error, _last_download_too_big
    _last_download_error = _last_download_too_big = None


class TooLarge(Exception):
    pass


def read_body(response: requests.Response, limit: Optional[int] = None, ceiling: Optional[int] = None):
    """A streamed response's body, read with a hard ceiling (too_big.MAX_DOWNLOAD, 2 GiB, the most a release asset
    can be): a Content-Length over it is refused before anything is read, and a body that passes it as it comes
    is stopped there (TooLarge). A body up to `limit` (too_big.LIMIT) is bytes, in memory, as response.content
    always was. A bigger one is written to a temporary file as it comes and given as a memoryview of the file,
    mapped (len, slices, hashing and PyMuPDF work on it; too_big.Releases uploads it from the file), so no body
    over the limit is held in memory whole. Sets response.content to the body."""
    global _last_download_too_big
    limit = too_big.LIMIT if limit is None else limit
    ceiling = too_big.MAX_DOWNLOAD if ceiling is None else ceiling
    n = (response.headers.get("Content-Length") or "").strip()
    if n.isdigit() and int(n) > ceiling:
        response.close()
        _last_download_too_big = int(n)
        raise TooLarge(f"Content-Length {n} bytes, over the {ceiling}-byte ceiling: not downloaded")
    chunks, size, spill = [], 0, None
    try:
        for chunk in response.iter_content(1 << 20):
            size += len(chunk)
            if size > ceiling:
                _last_download_too_big = size
                raise TooLarge(f"over the {ceiling}-byte ceiling after {size} bytes: stopped")
            if spill is None and size > limit:
                spill = tempfile.TemporaryFile(prefix="govbot-download-")
                for c in chunks:
                    spill.write(c)
                chunks = None
            if spill is not None:
                spill.write(chunk)
            else:
                chunks.append(chunk)
    except BaseException:
        if spill is not None:
            spill.close()
        response.close()
        raise
    if spill is None:
        body = b"".join(chunks)
    else:
        spill.flush()
        body = memoryview(mmap.mmap(spill.fileno(), 0, access=mmap.ACCESS_READ))
        spill.close()  # the mapping keeps the (already unlinked) file until it goes
    response._content = body
    response._content_consumed = True
    return body


def get_realistic_headers() -> dict:
    """Get realistic browser headers."""
    user_agents = [
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:109.0) Gecko/20100101 Firefox/121.0",
    ]

    return {
        "User-Agent": random.choice(user_agents),
        "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
        "Accept-Language": "en-US,en;q=0.9",
        # No "br": requests can only undo brotli when the brotli package is
        # installed (it isn't), so a server that answered in brotli left us
        # the still-compressed bytes -- every KS original was saved that way.
        "Accept-Encoding": "gzip, deflate",
        "Connection": "keep-alive",
    }


def record_failed_bill(
    bill_id: str,
    error_type: str,
    error_message: str,
    url: str = "",
    metadata_file: str = "",
    additional_info: Dict = None,
):
    """Record a failed bill for error tracking and reporting."""
    global failed_bills_tracker

    error_record = {
        "bill_id": bill_id,
        "error_type": error_type,
        "error_message": error_message,
        "url": url,
        "metadata_file": metadata_file,
        "timestamp": datetime.now().isoformat(),
        "additional_info": additional_info or {},
    }

    # Add to global tracker
    if error_type == "download":
        failed_bills_tracker["failed_downloads"].append(error_record)
    elif error_type == "parsing":
        failed_bills_tracker["failed_parsing"].append(error_record)
    elif error_type == "save":
        failed_bills_tracker["failed_saves"].append(error_record)
    elif error_type == "too_big":  # over too_big.LIMIT with no text, or over MAX_DOWNLOAD
        failed_bills_tracker.setdefault("too_big", []).append(error_record)

    failed_bills_tracker["total_failed"] += 1


def get_failed_bills_summary() -> Dict:
    """
    Return the current run's failed-bill tracker for the caller to print/report.

    Deliberately does not write anything to disk: a failed download of one
    document within an otherwise-fine bill isn't a bill-processing error (that's
    what .windycivi/errors/ is for -- missing_session, unknown_session, etc.),
    it's a per-run transient we want visible in the run's own summary output,
    not a permanent record persisted into the repo.
    """
    global failed_bills_tracker
    return failed_bills_tracker


def reset_error_tracking():
    """Reset the global error tracking for a new run."""
    global failed_bills_tracker
    failed_bills_tracker = {
        "failed_downloads": [],
        "failed_parsing": [],
        "failed_saves": [],
        "too_big": [],
        "total_failed": 0,
    }


def download_with_retry(
    url: str,
    max_retries: int = 3,
    delay: float = 1.0,
    use_aggressive_mode: bool = False,
) -> Optional[requests.Response]:
    """Download with basic retry logic and exponential backoff."""
    global _last_download_error, _last_download_too_big
    _last_download_error = None
    _last_download_too_big = None

    for attempt in range(max_retries):
        try:
            # Add a small random delay to be respectful
            time.sleep(delay + random.uniform(0.5, 1.5))

            # Get headers
            headers = get_realistic_headers()

            # Make the request
            response = session.get(
                url,
                headers=headers,
                timeout=30,
                verify=False,
                allow_redirects=True,
                stream=True,  # read by read_body, with its ceiling
            )

            response.raise_for_status()
            read_body(response)
            return response

        except TooLarge as e:
            print(f"   ❌ Too big to download: {e} ({url})")
            _last_download_error = f"too big: {e}"
            return None

        except requests.exceptions.HTTPError as e:
            # malegislature.gov (and possibly other sites) sometimes returns a
            # non-2xx status code -- e.g. 404 -- while still serving a genuine,
            # complete PDF in the body. raise_for_status() above discards that
            # response before anything gets a chance to look at the body.
            # Confirmed live 2026-08-08: real %PDF- content sitting behind a
            # 404 status for MA bills that were being wrongly recorded as
            # totally missing. Only trust this for an unambiguous PDF magic
            # byte match -- narrow enough that it can't accidentally let an
            # actual error page (which would never start with %PDF-) through.
            if e.response is not None:
                try:
                    read_body(e.response)
                except TooLarge as big:
                    print(f"   ❌ Too big to download: {big} ({url})")
                    _last_download_error = f"too big: {big}"
                    return None
                except requests.exceptions.RequestException:
                    e.response._content = b""
            if e.response is not None and e.response.content[:5] == b"%PDF-":
                print(
                    f"   ⚠️ Got HTTP {e.response.status_code} but body is a "
                    f"real PDF -- using it anyway"
                )
                return e.response

            if e.response is not None and e.response.status_code == 404:
                # A genuine 404 (no valid PDF body behind it, checked above)
                # means the resource doesn't exist -- retrying with backoff
                # won't change that, it just burns 3x the time on every one
                # of these for nothing. Distinct from a timeout/connection
                # error/5xx, which can be transient and are worth retrying.
                print(f"   ❌ 404 Not Found, not retrying: {url}")
                _last_download_error = str(e)
                return None

            print(f"   ⚠️ Attempt {attempt + 1} failed: {e}")
            _last_download_error = str(e)
            if attempt < max_retries - 1:
                wait_time = delay * (2**attempt) + random.uniform(1, 3)
                print(f"   ⏳ Waiting {wait_time:.1f}s before retry...")
                time.sleep(wait_time)
            else:
                print(f"   ❌ All {max_retries} attempts failed for {url}")
                return None

        except requests.exceptions.RequestException as e:
            print(f"   ⚠️ Attempt {attempt + 1} failed: {e}")
            _last_download_error = str(e)
            if attempt < max_retries - 1:
                # Exponential backoff with jitter
                wait_time = delay * (2**attempt) + random.uniform(1, 3)
                print(f"   ⏳ Waiting {wait_time:.1f}s before retry...")
                time.sleep(wait_time)
            else:
                print(f"   ❌ All {max_retries} attempts failed for {url}")
                return None

    return None


def download_bill_text(url: str, delay: float = 1.0) -> Optional[bytes]:
    """
    Download bill XML from a URL.

    Args:
        url: URL to download from
        delay: Delay between requests to be respectful

    Returns:
        The response body exactly as the server sent it (bytes), or None if
        failed. Not response.text: that decodes with a guessed charset, and the
        file we save must be the state's own bytes.
    """
    try:
        response = download_with_retry(url, max_retries=3, delay=delay)
        if not response:
            return None

        content_type = response.headers.get("content-type", "").lower()
        content = response.content
        head = bytes(content[:1000]).decode("utf-8", "replace")

        # Check content type
        if (
            "xml" in content_type
            or head.strip().lstrip("﻿").startswith("<?xml")
            or "<bill>" in head
        ):
            return content
        else:
            print(f"⚠️ Unexpected content type: {content_type} for {url}")
            return None

    except Exception as e:
        print(f"❌ Error downloading {url}: {e}")
        return None


# Compatibility functions for congress.gov (kept for backward compatibility but simplified)
def rotate_session():
    """Return the session (kept for compatibility)."""
    return session


def get_congress_gov_headers() -> dict:
    """Get headers for congress.gov (same as realistic headers)."""
    return get_realistic_headers()


def fetch_working_proxies():
    """Placeholder function (no longer fetches proxies)."""
    pass
