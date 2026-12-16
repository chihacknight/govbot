#!/usr/bin/env python3
"""Daily scraper-error digest -- catches scrape failures *the same day they
happen*, instead of the weekly bill-discovery audit's multi-day flatline
window or a human stumbling onto them months later in a GitHub Actions log.

Built 2026-10-02 after a real incident: usa-legislation's scrape crashed on
an unhandled `KeyError: 'Concurrent Resolution Rejected'` in the openstates
`usa` scraper, got misclassified as H3_RATE_LIMITED by scrape.sh's failure
regex (a bare "429" false-matched a logged bill number, "HR 429" -- see
actions/scrape/scrape.sh's ERROR_SUMMARY comment), fell back to nightly data,
and the whole run still showed GREEN in GitHub's UI. Nothing paged on it:
the annotation is a ::warning::, not ::error::, GitHub doesn't notify on
warnings, and the weekly audit only flags a 7+ day bill-discovery flatline --
this run still had fallback bills, so no flatline. The gap: a per-run
failure masked by a successful fallback was invisible everywhere except the
raw Action log.

Three checks, run nightly for every CURRENTLY ACTIVE (non-paused) state --
paused states have no fresh runs to check, so including them would only add
stale noise:

  1. Failure signal: read today's entry (if any) from each scraper repo's
     committed `.windycivi/warning_history.json` (durable, PR #189; now also
     carries failure_type/error_summary, see scrape.sh). No live API calls,
     no retention risk -- same shape the weekly audit already relies on.
     Filtered through NOISE_PATTERNS below, built empirically from a real
     12-state sample (tamara-notes session, 2026-10-02), not guessed:
     self-logged WARNING lines like "no session provided, using active
     sessions" and "Duplicate entry in 'documents'" showed up as the
     overwhelming majority of warning volume on both usa and gu while
     representing zero actual problems. A failure_type of NONE, or a known
     benign out-of-session code (S1_*/S2_*), is skipped outright -- not a
     failure to report. Everything else surfaces, UNCLASSIFIED (UNKNOWN)
     included on purpose: an error the regex bucketing doesn't recognize is
     exactly what a human should see, not what gets filtered out.

  2. Runner/infra signal: a failure class the committed-file check above
     structurally cannot see, because the job never produces a
     scrape-summary.json at all. Confirmed live on fl/ma-legislation
     (2026-09-29 runs): "The job has exceeded the maximum execution time
     while awaiting a runner for 24h0m0s", then cancelled -- nothing to read
     from any committed file. This needs one live GitHub Actions API call per
     active state (same call shape as actions/fleet-monitor/fleet_poller.py)
     to catch a `cancelled`/`timed_out` conclusion or a run still not
     `completed` long after it should be.

This script lives in its own action (actions/openstates-scrape-audits/),
scoped specifically to the OpenStates-based bill scraper pipeline
(actions/scrape/, jurisdictions.yml) -- it has no visibility into
the other scraper pipelines in this repo (actions/scrape-elections/,
actions/scrape-maps/), hence the explicit
"openstates" in the name. Separate from actions/pipeline-manager/
(repo/template provisioning) -- the only functional tie to
pipeline-manager is reading its config (jurisdictions.yml)
for the active/paused state list, via the relative path below, not shared
ownership of any file here.

  3. Vote keys: the formatter's findings that a state's vote `dedupe_key` stopped
     meaning one roll call (keys renamed on the same website, or a key that now names
     another vote: actions/format/utils/bill_guards.py guard (d)). Readers count votes
     by dedupe_key, so either one miscounts votes until the rule learns the new keys.
     Read from every session's data repo (manual ones too: IL's runs are started by
     hand) and every running old repo, from the committed
     `.windycivi/errors/vote_key_changes.json`; findings from the last 2 nights.

Usage: python3 daily-scraper-error-digest.py [--report-file path.md]
"""
import argparse
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path


sys.path.insert(0, str(Path(__file__).resolve().parent))
from repos import running_scrapers, state_repos  # noqa: E402  (jurisdictions.yml)

SCRIPT_DIR = Path(__file__).resolve().parent

GITHUB_API = "https://api.github.com"

# Benign by construction -- a scraper telling you what session it picked, or
# that it already has this document from an earlier page, is not a failure.
# Confirmed empirically (not guessed): these two patterns were 66/66 and 3/3
# of usa's and gu's respective warning samples on 2026-10-02, zero of which
# indicated an actual problem. Substring match against error_summary and each
# sample_warning line -- add to this list as real noise patterns turn up,
# same empirical approach as the weekly audit's gu/or/nv flatline exceptions.
NOISE_PATTERNS = [
    "no session provided, using active sessions",
    "Duplicate entry in 'documents'",
]

# failure_type values that are not failures worth a human's attention.
# NONE: the run actually succeeded. S1_*/S2_*: already-classified benign
# out-of-session codes (see scrape.sh) -- a paused/off-season state failing
# to find bills is expected, not news.
BENIGN_FAILURE_PREFIXES = ("NONE", "S1_", "S2_")

# How long a scheduled scrape run may sit before "still not completed" itself
# becomes the finding (mirrors the real fl/ma incident: a 24h runner wait).
# Deliberately generous -- the point is to catch a run that's stuck, not to
# police normal multi-hour scrapes (today's usa run alone took 2h22m).
STUCK_RUN_HOURS = 20

# Written by the formatter (actions/format/utils/bill_guards.py, guard (d)), kept 7 nights.
VOTE_KEY_FILE = ".windycivi/errors/vote_key_changes.json"


def fetch_raw_json(org: str, repo: str, path: str) -> dict | None:
    url = f"https://raw.githubusercontent.com/{org}/{repo}/main/{path}"
    try:
        with urllib.request.urlopen(url, timeout=15) as resp:
            return json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        print(f"  fetch error {url}: HTTP {e.code}", file=sys.stderr)
        return None
    except Exception as e:
        print(f"  fetch error {url}: {e}", file=sys.stderr)
        return None


def _github_api_get(url: str) -> dict | None:
    headers = {
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
    }
    token = os.environ.get("GITHUB_TOKEN")
    if token:
        headers["Authorization"] = f"Bearer {token}"
    req = urllib.request.Request(url, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            return json.loads(resp.read().decode())
    except urllib.error.HTTPError as e:
        print(f"  API error {url}: HTTP {e.code}", file=sys.stderr)
        return None
    except Exception as e:
        print(f"  API error {url}: {e}", file=sys.stderr)
        return None


def load_active_scrapers() -> list[tuple[str, str]]:
    """[(label, owner/scraper-repo)] whose workflow runs (jurisdictions.yml): a manual
    state's old scraper repo (label = the state code) and each scheduled session pair
    (label = the pair, e.g. tx-90r)."""
    return running_scrapers()


def is_noise(failure_type: str, error_summary: str, sample_warnings: list[str]) -> bool:
    # These two dimensions are independent findings, not one combined gate --
    # a run can exit 0 (failure_type NONE) while self.warning() is quietly
    # dropping bills (exactly PR #187's original MA case: "Server Error on
    # {}" for over a month, every run reporting success). Short-circuiting on
    # a benign failure_type before ever looking at the warnings would hide
    # precisely that scenario, which defeats the point of this digest.
    failure_is_benign = any(failure_type.startswith(p) for p in BENIGN_FAILURE_PREFIXES)
    if not failure_is_benign:
        return False
    # failure_type is benign -- still surface if any warning line looks real
    # (doesn't match a known-noise pattern). No warnings at all -> nothing to
    # surface.
    if not sample_warnings:
        return True
    return all(any(p in w for p in NOISE_PATTERNS) for w in sample_warnings)


def check_failure_signal(scraper: str, now: datetime) -> dict | None:
    org, repo = scraper.split("/", 1)
    wh = fetch_raw_json(org, repo, ".windycivi/warning_history.json")
    if not wh:
        return None
    # The most recent committed day, not a hardcoded "today" -- a nightly
    # cron's UTC date doesn't line up exactly with each state's own scrape
    # schedule (confirmed live: this script ran on 2026-10-03 UTC while
    # usa's most recent entry was still dated 2026-10-02). Bounded to the
    # last 2 days so a long-stale entry from a since-paused state doesn't
    # get re-surfaced as if it just happened.
    latest_date = max(wh.keys(), default=None)
    if latest_date is None:
        return None
    age_days = (now.date() - datetime.strptime(latest_date, "%Y-%m-%d").date()).days
    if age_days > 2:
        return None
    entry = wh[latest_date]
    if "failure_type" not in entry:
        # Pre-rollout entry, written before scrape.sh started recording
        # failure_type/error_summary -- absence is not itself a finding (it
        # would otherwise default to a false "UNKNOWN" for every repo until
        # each one's next scrape run picks up the updated template).
        return None
    failure_type = entry["failure_type"]
    error_summary = entry.get("error_summary", "")
    sample_warnings = entry.get("sample_warnings", [])
    if is_noise(failure_type, error_summary, sample_warnings):
        return None
    return {
        "date": latest_date,
        "failure_type": failure_type,
        "error_summary": error_summary,
        "warning_count": entry.get("warning_count", 0),
        "error_count": entry.get("error_count", 0),
    }


def check_vote_keys(data_repo: str, now: datetime) -> dict | None:
    """The last 2 nights' vote key findings in a data repo: {"kinds": {kind: n}, "example": entry}."""
    org, repo = data_repo.split("/", 1)
    entries = fetch_raw_json(org, repo, VOTE_KEY_FILE)
    if not isinstance(entries, list):
        return None
    recent = []
    for e in entries:
        try:
            night = datetime.fromisoformat(str(e["night"])[:10]).date()
        except (TypeError, KeyError, ValueError):
            continue
        if (now.date() - night).days <= 2:
            recent.append(e)
    if not recent:
        return None
    kinds: dict[str, int] = {}
    for e in recent:
        # The formatter keeps 50 per kind per night and counts the rest in a "more" entry.
        n = e.get("more") if isinstance(e.get("more"), int) else 1
        kinds[str(e.get("kind"))] = kinds.get(str(e.get("kind")), 0) + n
    example = next((e for e in recent if "more" not in e), recent[0])
    return {"kinds": kinds, "example": example}


def load_data_repos() -> list[tuple[str, str]]:
    """[(label, owner/data-repo)] the formatter writes to: every session pair's, whatever
    its schedule (IL 104th is manual), and each running old repo's."""
    return sorted((r["label"], r["data"]) for code, repos in state_repos().items() for r in repos
                  if r["data"] and (r["label"] != code or r["running"]))


def check_runner_signal(scraper: str, now: datetime) -> dict | None:
    url = (
        f"{GITHUB_API}/repos/{scraper}/actions/workflows/"
        f"openstates-scrape.yml/runs?{urllib.parse.urlencode({'per_page': 1})}"
    )
    data = _github_api_get(url)
    if not data:
        return None
    runs = data.get("workflow_runs", [])
    if not runs:
        return None
    run = runs[0]
    conclusion = run.get("conclusion")
    status = run.get("status")
    created_at = run.get("created_at")
    if conclusion in ("cancelled", "timed_out", "failure"):
        return {"status": status, "conclusion": conclusion, "html_url": run.get("html_url")}
    if status != "completed" and created_at:
        started = datetime.fromisoformat(created_at.replace("Z", "+00:00"))
        hours = (now - started).total_seconds() / 3600
        if hours >= STUCK_RUN_HOURS:
            return {
                "status": status,
                "conclusion": conclusion,
                "hours_running": round(hours, 1),
                "html_url": run.get("html_url"),
            }
    return None


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--report-file", default=None)
    args = parser.parse_args()

    now = datetime.now(timezone.utc)
    today_str = now.strftime("%Y-%m-%d")
    active_scrapers = load_active_scrapers()

    failure_findings = {}
    runner_findings = {}
    vote_key_findings = {}

    for i, (code, scraper) in enumerate(active_scrapers, 1):
        print(f"[{i}/{len(active_scrapers)}] {code} ({scraper})...", file=sys.stderr)
        finding = check_failure_signal(scraper, now)
        if finding:
            failure_findings[code] = finding
        runner_issue = check_runner_signal(scraper, now)
        if runner_issue:
            runner_findings[code] = runner_issue

    data_repos = load_data_repos()
    for label, data_repo in data_repos:
        keys = check_vote_keys(data_repo, now)
        if keys:
            vote_key_findings[label] = keys

    lines = [f"# Daily scraper-error digest -- {today_str}", ""]
    labels = [code for code, _ in active_scrapers]
    lines.append(f"Checked {len(labels)} active scrapers: {', '.join(labels)}")
    lines.append("")

    lines.append(f"## Scrape failures today ({len(failure_findings)})")
    lines.append("")
    if failure_findings:
        for code, d in sorted(failure_findings.items()):
            lines.append(f"- ⚠️ **{code}** ({d['date']}): `{d['failure_type']}` -- {d['error_summary'] or '(no error text captured)'}")
            lines.append(f"  - {d['warning_count']} warnings, {d['error_count']} errors")
    else:
        lines.append("None.")
    lines.append("")

    lines.append(f"## Runs that never completed / got stuck ({len(runner_findings)})")
    lines.append("")
    if runner_findings:
        for code, d in sorted(runner_findings.items()):
            if "hours_running" in d:
                lines.append(f"- 🕐 **{code}**: still `{d['status']}` after {d['hours_running']}h -- {d['html_url']}")
            else:
                lines.append(f"- ❌ **{code}**: {d['conclusion']} -- {d['html_url']}")
    else:
        lines.append("None.")
    lines.append("")

    lines.append(f"## Vote keys that changed meaning ({len(vote_key_findings)})")
    lines.append("")
    lines.append(f"Read from {len(data_repos)} data repos (every session's, manual ones too).")
    lines.append("")
    if vote_key_findings:
        for code, d in sorted(vote_key_findings.items()):
            kinds = ", ".join(f"{n} {kind}" for kind, n in sorted(d["kinds"].items()))
            e = d["example"]
            lines.append(f"- 🔑 **{code}**: {kinds}; e.g. {e.get('bill')} `{e.get('id')}` "
                         f"({e.get('old_key') or e.get('was')} -> {e.get('new_key') or e.get('now')})")
        lines.append("  - Teach the vote rule (`_find_vote` / `logs_jsonl.rs` `vote_identity`) the new keys, "
                     "and check `.windycivi/errors/vote_key_changes.json` in the data repo.")
    else:
        lines.append("None.")
    lines.append("")

    lines.append(
        "Noise already filtered: `NONE`/`S1_*`/`S2_*` failure types, and warning sets "
        "made up entirely of known-benign lines (`no session provided...`, `Duplicate "
        "entry in 'documents'`). Add new confirmed-noise patterns to `NOISE_PATTERNS` "
        "in this script as they turn up -- don't guess ahead of time."
    )

    report = "\n".join(lines)
    print("\n" + report)

    if args.report_file:
        Path(args.report_file).write_text(report)
        print(f"\nReport written to {args.report_file}", file=sys.stderr)


if __name__ == "__main__":
    main()
