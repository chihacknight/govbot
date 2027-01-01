"""Harvest workflow-run logs GitHub hasn't been shipped before, as labeled batches.

The logs counterpart to fleet_poller: all GitHub-logs REST knowledge lives here.
Each hourly sweep ships only runs newer than the per-(repo, workflow) watermark, or
still waiting below it (watermark.py), so re-running an unchanged window ships
nothing. For every new *completed* run it downloads the log archive, unpacks the
per-job logs, parses the
RFC 3339 timestamp GitHub prefixes on every line, drops known-noise lines, and
applies a volume policy — full logs for a failed/cancelled run (bounded to the last
~MAX_FAILURE_BYTES so a pathological multi-MB dump can't time out the push or trip
Loki's rate limit), the last ~100 lines for a success — then groups the result into
batches labeled ``org``/``state``/``workflow``/``outcome`` for logs_shipper.

Four rules keep the watermark honest against partial progress:

- The watermark is the highest run id shipped. Every run that was seen and couldn't
  ship yet (still in progress, put off by the request budget, or its archive fetch
  failed) is remembered beside it as a waiting entry, ``<watermark key>#<run id>``
  with its creation time, and ships once it can. So no run blocks the runs after it,
  gets skipped, or ships twice. The entry goes when the run ships or is past the
  bounds below, never because GitHub left the run out of a listing.
- The watermark is keyed per (repo, *workflow*), not per repo: each workflow's run
  stream is independent.
- Archives are downloaded in the order the runs finished, across the whole fleet, so
  when the GitHub request budget runs out, what waits for the next sweep is the runs
  with the most time left in the look-back window. That is normal on a busy
  sweep and only noted. It becomes an error once a waiting run is old enough
  (DEFERRED_HOURS_LIMIT) that the next sweep might come too late for it.
- The look-back window bounds *every* sweep, not just a cold start: only runs that
  finished within the last LOOKBACK_HOURS are candidates. A run must also have been
  created within MAX_RUN_HOURS, because the listing is ordered by creation and pages
  just far enough to cover that, and because GitHub touches ``updated_at`` again when
  a run's logs expire after 90 days. The trade, same as the cold-start rule: a
  collector outage longer than a day loses the overflow, by the same budget
  rationale, and loses it *by policy* rather than by a silent page cutoff.

Timestamps: an hourly collector ships logs from runs that finished up to an hour
(or, on a cold cache, a day) earlier — older than Grafana Cloud Loki's ingest
window, which was probed and found to *silently discard* such samples (it answers
the push 204, then drops the line). So every entry is stamped at **collection
time** — this sweep's `now`, plus a per-stream offset for ordering — which always
lands inside the window. The run's real event time is preserved as ``event_time``
structured metadata, so logs stay correlatable to when they happened without
relying on the index timestamp. run/job identity rides in metadata too, never
labels. See README "Logs" for the probe result and this decision.
"""

import os
import re
import urllib.parse
import zipfile
from datetime import datetime, timedelta, timezone
from io import BytesIO

from http_util import RequestFailed, request_json, request_with_retry
from logs_shipper import is_bad_label_value

GITHUB_API = "https://api.github.com"

# The harvest window: only runs that finished within the last LOOKBACK_HOURS ship, on
# every sweep (see module docstring), and only runs created within MAX_RUN_HOURS: the
# longest seen took 48 hours, mostly waiting for a runner. Run listings page
# RUNS_PER_PAGE at a time, stopping as soon as a page dips past MAX_RUN_HOURS (or runs
# short), capped at MAX_RUN_PAGES: 120 runs per repo in 3 days, and the busiest repo
# has had 74. Page 1 is enough for all but the busiest two.
LOOKBACK_HOURS = 24
MAX_RUN_HOURS = 72
# A run left for the next sweep must still be inside the window when it comes. GitHub
# starts the hourly job late: gaps of 11 hours have been seen, so 12 leaves room.
DEFERRED_HOURS_LIMIT = 12
RUNS_PER_PAGE = 30
MAX_RUN_PAGES = 4

# Outcomes whose logs we keep in full — the ones an operator debugs. Deliberately
# wider than the task's named "failed/cancelled": timed_out and startup_failure
# are equally debuggable failures. Everything else (a success) is tailed to the
# last SUCCESS_TAIL lines: proof it ran, not a transcript.
FULL_LOG_OUTCOMES = frozenset({"failure", "cancelled", "timed_out", "startup_failure"})
SUCCESS_TAIL = 100

# A failure keeps its full log, but bounded to the tail — where the error and
# traceback land. An unbounded dump is a real problem, not a hypothetical: a
# Florida sweep measured ~9 MB in one run, which times out the push, trips Loki's
# ingestion rate limit (429), and threatens the 50 GB/mo budget. The tail up to
# this many bytes captures the failure while keeping each push small.
MAX_FAILURE_BYTES = 256 * 1024

# RFC 3339 with an optional fractional part and a literal Z, the exact form GitHub
# prefixes on every Actions log line (fractional part is up to 9 digits — more
# than datetime.fromisoformat accepts, so it is parsed by hand).
_TIMESTAMP = re.compile(r"^(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2})(?:\.(\d+))?Z$")


class BudgetExhausted(RuntimeError):
    """This sweep may make no more GitHub requests; what is left waits for the next."""


def _to_ns(token: str):
    """Epoch nanoseconds for a GitHub log timestamp token, or None if it isn't one."""
    match = _TIMESTAMP.match(token)
    if not match:
        return None
    when = datetime.fromisoformat(match.group(1)).replace(tzinfo=timezone.utc)
    nanoseconds = int(when.timestamp()) * 1_000_000_000
    fraction = match.group(2)
    if fraction:
        nanoseconds += int((fraction + "000000000")[:9])
    return nanoseconds


def _ns_to_iso(nanoseconds: int) -> str:
    """Render epoch nanoseconds as an RFC 3339 UTC string, losslessly (9 fractional
    digits) — the form the original log line carried. Kept as structured metadata
    (``event_time``) so an entry stamped at collection time is still correlatable
    to when the event actually happened."""
    whole = datetime.fromtimestamp(nanoseconds // 1_000_000_000, tz=timezone.utc)
    return whole.strftime("%Y-%m-%dT%H:%M:%S") + f".{nanoseconds % 1_000_000_000:09d}Z"


def unpack_archive(archive_bytes: bytes):
    """The per-job log texts in a run's log archive, as ``(name, text)`` sorted by
    name. GitHub's zip carries each job's full log at the top level (``N_job.txt``)
    and duplicates it split by step under a ``job/`` folder; we read only the
    top-level per-job files so no line is counted twice."""
    texts = []
    with zipfile.ZipFile(BytesIO(archive_bytes)) as archive:
        for name in archive.namelist():
            if "/" in name or not name.endswith(".txt"):
                continue
            texts.append((name, archive.read(name).decode("utf-8", errors="replace")))
    return sorted(texts, key=lambda pair: pair[0])


def parse_log_text(text: str, fallback_ns: int):
    """Parse ``(timestamp_ns, message)`` for each line of a job log.

    GitHub stamps every line ``<rfc3339> <message>``. A line without a parseable
    stamp (a wrapped continuation of the previous line) keeps its full text and
    inherits the last seen timestamp, defaulting to ``fallback_ns`` before the
    first stamp — so an unparseable line is preserved, never dropped or mis-timed
    into a different second.
    """
    lines = []
    last_ns = fallback_ns
    for raw in text.splitlines():
        head, _, rest = raw.partition(" ")
        # _to_ns alone decides: a spaceless non-timestamp line still parses to
        # None, and a bare timestamp with no trailing space is a stamp with an
        # empty message (noise-dropped), not content.
        stamp = _to_ns(head)
        if stamp is None:
            lines.append((last_ns, raw))
        else:
            last_ns = stamp
            lines.append((stamp, rest))
    return lines


def _is_noise(message: str) -> bool:
    """Drop empty lines and Actions grouping markers — structural noise with no
    diagnostic value. Kept deliberately small and conservative: real log content,
    including warnings, is never filtered."""
    stripped = message.strip()
    if not stripped:
        return True
    return stripped.startswith("##[group]") or stripped.startswith("##[endgroup]")


def apply_volume_policy(entries, outcome):
    """The last SUCCESS_TAIL lines for a green run (proof it ran, not a transcript);
    a debuggable outcome (failure/cancelled/timed out) keeps its full log, bounded
    to the last ~MAX_FAILURE_BYTES — the tail, where the error and traceback land.
    An over-cap failure is truncated with a marker line naming how many lines were
    dropped, so an unbounded dump can't time out the push, trip Loki's rate limit,
    or blow the volume budget. ``entries`` are (event_ns, message, job) tuples."""
    if outcome not in FULL_LOG_OUTCOMES:
        return entries[-SUCCESS_TAIL:]
    total = 0
    kept = 0  # entries retained from the end
    for index in range(len(entries) - 1, -1, -1):
        total += len(entries[index][1].encode("utf-8")) + 1
        if total > MAX_FAILURE_BYTES and kept:
            break
        kept += 1
    if kept == len(entries):
        return entries
    tail = entries[len(entries) - kept:]
    marker = (tail[0][0],
              f"[fleet-monitor] {len(entries) - kept} earlier line(s) dropped — "
              f"failure log capped at ~{MAX_FAILURE_BYTES // 1024} KB", tail[0][2])
    return [marker] + tail


def harvest_run(run, archive_bytes, now):
    """Labeled entries for one run's logs: unpack → parse → drop noise → apply the
    volume policy. Each entry carries the run's identity (id, url) and its job (the
    archive member name, e.g. ``1_scrape``) in structured metadata, not labels — so
    a multi-job run's lines stay attributable per job without a label. Unstamped
    lines fall back to the run's creation time (or ``now``)."""
    created_ns = _to_ns(run.get("created_at") or "")
    fallback_ns = created_ns if created_ns is not None else int(now.timestamp()) * 1_000_000_000
    parsed = []
    for name, text in unpack_archive(archive_bytes):
        job = name.removesuffix(".txt")
        for stamp, message in parse_log_text(text, fallback_ns):
            if not _is_noise(message):
                parsed.append((stamp, message, job))
    parsed = apply_volume_policy(parsed, run.get("conclusion"))
    base = {"run_id": str(run["id"])}
    if run.get("html_url"):
        base["run_url"] = run["html_url"]
    # timestamp_ns here is the original *event* time — harvest_logs re-stamps it to
    # collection time before shipping (see the module "Timestamps" note), but keeps
    # it as the ordering key and preserves it as event_time metadata.
    return [
        {"timestamp_ns": stamp, "line": message,
         "metadata": {**base, "job": job, "event_time": _ns_to_iso(stamp)}}
        for stamp, message, job in parsed
    ]


def _is_active(run):
    return run.get("status") != "completed" or run.get("conclusion") is None


def _finished_ns(run):
    """When a completed run finished; its creation time if GitHub gives no other."""
    return _to_ns(run.get("updated_at") or "") or _to_ns(run.get("created_at") or "")


def _hours_before(now, hours):
    return int((now - timedelta(hours=hours)).timestamp()) * 1_000_000_000


def _select_new(runs, last_id, waiting, now):
    """Runs not shipped yet, in ascending id order: past the watermark or waiting
    below it, created within MAX_RUN_HOURS, and either active or finished within the
    look-back window. The window applies on every sweep, not just a cold start
    (module docstring, last rule): it is what lets a lost cache recover the last day
    instead of the full history, and the creation bound is what guarantees selection
    never wants a run the paged listing didn't fetch."""
    selected = []
    # By id: a run can be on two pages when a new one starts while we page.
    for _, run in sorted({run["id"]: run for run in runs}.items()):
        if run["id"] <= last_id and run["id"] not in waiting:
            continue
        created_ns = _to_ns(run.get("created_at") or "")
        if created_ns is None or created_ns < _hours_before(now, MAX_RUN_HOURS):
            continue
        if not _is_active(run) and _finished_ns(run) < _hours_before(now, LOOKBACK_HOURS):
            continue
        selected.append(run)
    return selected


# Label validation at harvest time uses the shipper's own predicate
# (logs_shipper.is_bad_label_value), so a bad label surfaces as a per-repo error
# and the run is not marked shipped — if it were left for encode_logs to drop, the
# batch would vanish after the watermark had already advanced, losing those logs
# permanently. One predicate, one owner: the two modules cannot disagree.
_bad_label = is_bad_label_value


def harvest_logs(jurisdictions, watermarks, fetch_runs, fetch_archive, now,
                 note=lambda message: None):
    """Harvest new-run logs across the fleet as labeled batches.

    ``fetch_runs(org, repo, workflow) -> [run]`` and
    ``fetch_archive(org, repo, run_id) -> bytes`` are injectable (live GitHub by
    default via ``github_log_fetchers``; fakes in tests). ``watermarks`` maps
    ``"<org>/<repo>/<workflow>"`` to the last shipped run id, and the same key plus
    ``#<run id>`` to the creation time of each run seen but not shipped yet. ``now`` is a
    tz-aware datetime anchoring the look-back window (which bounds every sweep);
    pass the same anchor to ``github_log_fetchers`` so pagination agrees with it.

    Returns ``(batches, new_watermarks, errors)``. Never raises per repo: a failed
    run listing or archive fetch is recorded in ``errors`` and skipped, exactly as
    the poller records a per-repo failure — one bad repo never aborts the sweep.

    A session pair is listed in the config before its repos exist, so a 404 on a
    repo no watermark knows is "not created yet": told to ``note(message)``, not an
    error. A repo that shipped logs before and now answers 404 is still an error.
    """
    grouped = {}
    pending = []
    unshipped = {}  # watermark key -> {run id: created_at} of the runs still to ship
    new_watermarks = dict(watermarks)
    errors = []
    for jurisdiction in jurisdictions:
        org, state, repo = jurisdiction["org"], jurisdiction["state"], jurisdiction["repo"]
        for workflow in jurisdiction["expected_workflows"]:
            key = f"{org}/{repo}/{workflow}"
            if any(_bad_label(value) for value in (org, state, workflow)):
                # The shipper would drop this batch; erroring here instead keeps
                # the watermark untouched, so nothing is marked shipped that never
                # made it into a payload.
                errors.append(f"{org}/{repo} {workflow}: control character in label value")
                continue
            last_id = watermarks.get(key, 0)
            try:
                runs = fetch_runs(org, repo, workflow)
            except Exception as error:
                if (isinstance(error, RequestFailed) and error.status == 404
                        and not any(k.startswith(f"{org}/{repo}/") for k in watermarks)):
                    note(f"{org}/{repo}: not created yet (404), skipped")
                    break  # its other workflows would only ask again
                errors.append(f"{org}/{repo} {workflow}: {error}")
                continue
            waiting = {int(k.rpartition("#")[2]): created for k, created in watermarks.items()
                       if k.startswith(f"{key}#")}
            selected = _select_new(runs, last_id, waiting, now)
            unshipped[key] = {run["id"]: run["created_at"] for run in selected}
            # A listing can miss a run, so only age ends the wait of an unlisted one.
            # An entry without a creation time (0) counts from now.
            for run_id in sorted(waiting.keys() - {run["id"] for run in runs}):
                created = waiting[run_id] or _ns_to_iso(_hours_before(now, 0))
                if _to_ns(created) >= _hours_before(now, MAX_RUN_HOURS):
                    unshipped[key][run_id] = created
            for run_id in sorted(waiting.keys() - unshipped[key].keys()):
                note(f"{org}/{repo} run {run_id}: given up on, its logs were never sent")
            for run in selected:
                if _is_active(run):
                    continue
                if _bad_label(run["conclusion"]):
                    # Same rule as above, per run: a label the shipper would
                    # reject must leave the run waiting, not silently lose it.
                    errors.append(f"{org}/{repo} run {run['id']}: control character in outcome")
                    continue
                pending.append((run["id"], key, org, state, repo, workflow, run))
    # First finished, first shipped, across the fleet: a spent budget leaves the runs
    # with the most time left in the window waiting, and no repo is last every time.
    deferred = []
    for run_id, key, org, state, repo, workflow, run in sorted(
            pending, key=lambda p: (_finished_ns(p[-1]), p[0])):
        try:
            entries = harvest_run(run, fetch_archive(org, repo, run_id), now)
        except BudgetExhausted:
            deferred.append(run)
            continue
        except Exception as error:
            # Couldn't ship this run's logs: it stays waiting, so the next sweep
            # retries it instead of stepping over it.
            errors.append(f"{org}/{repo} run {run_id}: {error}")
            continue
        if entries:
            grouped.setdefault((org, state, workflow, run["conclusion"], key), []).extend(entries)
        new_watermarks[key] = max(run_id, new_watermarks.get(key, 0))
        del unshipped[key][run_id]
    # Remember what is still to ship, and forget what shipped.
    for key, runs in unshipped.items():
        for entry in [k for k in new_watermarks if k.startswith(f"{key}#")]:
            del new_watermarks[entry]
        new_watermarks.update({f"{key}#{run_id}": created for run_id, created in runs.items()})
    if deferred:
        oldest = _finished_ns(deferred[0])
        message = (f"{len(deferred)} run(s) wait for the next sweep: GitHub request budget "
                   f"exhausted, oldest finished {_ns_to_iso(oldest)[:19]}Z")
        if oldest < _hours_before(now, DEFERRED_HOURS_LIMIT):
            errors.append(f"{message}, over {DEFERRED_HOURS_LIMIT} hours ago: may be lost")
        else:
            note(message)
    # Re-stamp every entry at collection time (see the module "Timestamps" note):
    # this sweep's `now`, plus a per-stream nanosecond offset assigned in
    # event-time order. Grafana Cloud silently discards samples older than its
    # ingest window (~hours) — accepting the push with a 204 but dropping the
    # line — so an event-time stamp on an older log would vanish. A collection-time
    # stamp always lands inside the window; the true event time rides in the
    # event_time metadata (added in harvest_run). The offset keeps each stream's
    # entries uniquely ordered and, because it counts up from `now`, strictly
    # after anything an earlier sweep shipped to the same stream.
    collection_ns = int(now.timestamp()) * 1_000_000_000
    batches = []
    for (org, state, workflow, outcome, key), entries in sorted(grouped.items()):
        entries.sort(key=lambda entry: entry["timestamp_ns"])  # true event-time order
        for offset, entry in enumerate(entries):
            entry["timestamp_ns"] = collection_ns + offset
        # Each batch names the watermark entry it belongs to, so the push side can
        # ship per workflow and advance only the watermarks whose batches actually
        # made it to Loki. encode_logs reads labels/entries only and ignores the key.
        batches.append({
            "labels": {"org": org, "state": state, "workflow": workflow, "outcome": outcome},
            "watermark_key": key,
            "entries": entries,
        })
    return batches, new_watermarks, errors


def github_log_fetchers(now=None, *, request_budget=None):
    """Live GitHub fetchers for run listings and log archives, authenticated with
    GITHUB_TOKEN when present (public reads work without it, at a lower rate limit).
    Mirrors fleet_poller's header construction; the archive endpoint 302-redirects
    to an Azure blob zip, which urllib follows, so request_with_retry returns the
    zip bytes. http_util strips the Authorization header on that cross-host
    redirect — Azure answers 403 to a forwarded GitHub token — so the download
    lands on the SAS-signed URL unauthenticated, as intended.

    ``now`` (tz-aware, default current UTC time) anchors the pagination boundary.
    It must be the same anchor harvest_logs selects with — the caller threads one
    ``now`` through both — or the module's "selection never wants a run pagination
    didn't fetch" guarantee breaks when the two clocks diverge (e.g. an explicit
    past ``--timestamp``).

    Runs are listed once per repo, not once per workflow: each run names its
    workflow file in ``path``, so ``fetch_runs`` keeps a repo's listing and hands
    each workflow its share. That saves one request per data repo per sweep.

    The run listing pages until it has covered MAX_RUN_HOURS: it stops as soon as
    a page runs short (no more runs) or its oldest run predates that boundary
    (everything older is outside _select_new's contract anyway), capped at
    MAX_RUN_PAGES. One page is enough for most repos; the busiest two need more on
    every sweep. Without them the watermark could leap over runs never fetched.
    """
    if now is None:
        now = datetime.now(timezone.utc)
    headers = {
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"

    def count_attempt():
        nonlocal request_budget
        if request_budget == 0:
            raise BudgetExhausted("GitHub request budget exhausted; deferred to the next sweep")
        request_budget -= 1

    budget_options = {} if request_budget is None else {"before_attempt": count_attempt}

    listings = {}

    def fetch_runs(org, repo, workflow):
        if (org, repo) not in listings:
            listings[org, repo] = list_repo_runs(org, repo)
        # GitHub may append "@<ref>" to the path.
        return [run for run in listings[org, repo]
                if run["path"].partition("@")[0] == f".github/workflows/{workflow}"]

    def list_repo_runs(org, repo):
        # One hour of slack past the bound so a run created right at it is fetched
        # by the same sweep that would select it.
        boundary_ns = _hours_before(now, MAX_RUN_HOURS + 1)
        runs = []
        for page in range(1, MAX_RUN_PAGES + 1):
            query = urllib.parse.urlencode(
                {"per_page": RUNS_PER_PAGE, "exclude_pull_requests": "true", "page": page}
            )
            url = f"{GITHUB_API}/repos/{org}/{repo}/actions/runs?{query}"
            page_runs = request_json(url, headers=headers, **budget_options).get("workflow_runs", [])
            runs.extend(page_runs)
            if len(page_runs) < RUNS_PER_PAGE:
                break
            # Only parseable stamps are evidence of age: a run with a missing or
            # garbled created_at must not fake "this page is old" and stop
            # pagination while in-window runs remain on later pages (the
            # watermark would then leap them). A full page with no parseable
            # stamp at all just pages on.
            stamps = [
                stamp
                for run in page_runs
                if (stamp := _to_ns(run.get("created_at") or "")) is not None
            ]
            if stamps and min(stamps) < boundary_ns:
                break
        return runs

    def fetch_archive(org, repo, run_id):
        return request_with_retry(
            f"{GITHUB_API}/repos/{org}/{repo}/actions/runs/{run_id}/logs",
            headers=headers, **budget_options,
        )

    return fetch_runs, fetch_archive
