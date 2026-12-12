#!/usr/bin/env python3
"""The weekly scraper-health audit -- combines two durable, committed
signals (new_bills_seen in govbot-data's .windycivi/latest_timestamp_seen.txt,
warning_history in govbot-openstates-scrapers' .windycivi/warning_history.json),
fetched live via raw.githubusercontent.com so it never depends on a local
clone (a stale local clone falsely flagged usa/mi/oh/pa/vi as frozen on
2026-10-02 -- confirmed via fleet-monitor's live poll that all 5 had
committed within the prior 14 hours; see
tamara-notes/scraper-status/56-state-audit-plan.md's "methodology
correction" section for the full story). No GITHUB_TOKEN required for
these fetches (raw.githubusercontent.com is unauthenticated).

Scope, deliberately bounded (per Tamara, 2026-10-02): bill-discovery
health only -- not text extraction, not field completeness (sponsors,
abstracts), not orphan tracking. Those are separate tools with their own
cadence.

Two checks:
  1. New-bill flatline: in-session states with 7+ consecutive days of zero
     new distinct bills. Hard-flagged -- zero is unambiguous (confirmed a
     low-but-nonzero trickle late in a session is normal, no per-state
     baseline needed to tell it apart from a stuck scraper). Exceptions:
     gu, or, nv (session-structure front-loading, confirmed empirically
     via a bill-introduction-date concentration scan, not guessed).
  2. Warning history: surfaced as a trend for human review, NOT
     auto-flagged -- raw warning count alone is unreliable (NY's 22,000
     was almost entirely one benign fallback message; DE's 459 was real
     vote-fetch failures). Severity needs reading actual message content,
     which this script doesn't attempt -- it just makes the trend visible.

Also writes output/weekly_bill_counts.json -- for all 56 states (not just
flagged ones), the sum of new_bills_seen over the last 7 recorded days.
Built 2026-10-03 to feed the (since retired) state status reference's "Weekly Bill
Count" column from real data on this script's own cadence, instead of a
separate manual lookup that would immediately go stale the way the rest of
that table did. This script already fetches the exact histogram needed for
the flatline check above; this just also sums it for every state, not only
the ones that flatlined.

"Flagged vs. investigated" tracking (the idea pulled from
actions/pipeline-manager/docs/staleness-audit-spec.md, never built until
now): a small committed state file, output/audit_tracking.json, so a
known issue doesn't re-alarm as if new every single week. The calling
workflow is responsible for committing this file back after each run --
see .github/workflows/weekly-scraper-audit.yml. It lives in output/,
separate from this script, so the directory's git history distinguishes
"the audit code changed" from "a scheduled run's output updated."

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

Usage: python3 weekly-scraper-audit.py [--report-file path.md]
"""
import argparse
import json
import re
import sys
import urllib.request
import urllib.error
from datetime import datetime
from pathlib import Path


sys.path.insert(0, str(Path(__file__).resolve().parent))
from repos import running_scrapers, state_repos  # noqa: E402  (jurisdictions.yml)

SCRIPT_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPT_DIR.parent.parent
SESSION_CALENDAR = REPO_ROOT / "actions" / "openstates-scrape-audits" / "session-calendar-2026.md"
TRACKING_FILE = SCRIPT_DIR / "output" / "audit_tracking.json"
WEEKLY_BILL_COUNTS_FILE = SCRIPT_DIR / "output" / "weekly_bill_counts.json"

FLATLINE_THRESHOLD_DAYS = 7

EXCEPTIONS = {
    "gu": "year-round legislature, 0 action logs ever -- this signal doesn't apply",
    "or": "short 35-day session -- bills legitimately front-load, confirmed 93% in one week",
    "nv": "special session -- bills legitimately front-load, confirmed 89% in one week",
}


def fetch_raw(org: str, repo: str, path: str) -> dict | None:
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


def load_scraper_status() -> dict[str, str]:
    """{code: "active" | "paused"}: active when any of the state's repos runs
    (jurisdictions.yml: a manual state's old repos, or a scheduled session pair)."""
    return {code: ("active" if any(r["running"] for r in repos) else "paused")
            for code, repos in state_repos().items()}


def merged(histories: list[dict | None]) -> dict:
    """Day-keyed dicts from several repos of one state, summed per day (numbers) or
    first-seen (anything else)."""
    out = {}
    for h in histories:
        for day, value in (h or {}).items():
            if isinstance(value, (int, float)) and isinstance(out.get(day, 0), (int, float)):
                out[day] = out.get(day, 0) + value
            elif isinstance(value, dict) and isinstance(out.get(day), dict):
                out[day] = {k: (out[day].get(k, 0) + v if isinstance(v, (int, float)) else out[day].get(k, v))
                            for k, v in {**out[day], **value}.items()}
            else:
                out.setdefault(day, value)
    return out


def load_session_info() -> dict[str, dict]:
    if not SESSION_CALENDAR.exists():
        return {}
    text = SESSION_CALENDAR.read_text()
    # Columns are: Code | Jurisdiction | Session | Convenes | Adjourns | In Session Now? | Notes
    # -- two columns (Jurisdiction, Session) between Code and Convenes, not one. A prior
    # version of this regex only skipped one, silently matching zero rows against the
    # current file (confirmed 2026-10-03: load_session_info() returned {} for all 56
    # states, meaning the flatline check below could never actually flag anything --
    # in_session was always False). Fixed to skip both.
    rows = re.findall(r"^\| (\w+) \| [^|]+\| [^|]+\| ([^|]+)\| ([^|]+)\| (✅|⏸️|❓) \|", text, re.M)
    out = {}
    for code, convenes_raw, adjourns_raw, status in rows:
        def parse(raw):
            m = re.match(r"\s*(\d{4}-\d{2}-\d{2})", raw)
            return m.group(1) if m else None
        out[code] = {
            "status": {"✅": "in", "⏸️": "out", "❓": "unknown"}[status],
            "convenes": parse(convenes_raw),
            "adjourns": parse(adjourns_raw),
        }
    return out


def find_zero_stretch(histogram: dict[str, int], as_of: datetime) -> int | None:
    if not histogram:
        return None
    dated_days = sorted(histogram.keys())
    earliest = datetime.strptime(dated_days[0], "%Y-%m-%d")
    if (as_of - earliest).days < FLATLINE_THRESHOLD_DAYS:
        return None
    last_nonzero = None
    for day in dated_days:
        if histogram[day] > 0:
            last_nonzero = day
    if last_nonzero is None:
        return (as_of - earliest).days
    return (as_of - datetime.strptime(last_nonzero, "%Y-%m-%d")).days


def session_line(info: dict | None) -> str:
    if not info:
        return "Session: unknown (not in calendar)"
    if info["convenes"] and info["adjourns"]:
        return f"Session: convenes {info['convenes']}, adjourns {info['adjourns']} (currently {info['status']} session)"
    return f"Session: no regular-session dates tracked (status: {info['status']})"


def load_tracking() -> dict:
    if TRACKING_FILE.exists():
        return json.loads(TRACKING_FILE.read_text())
    return {}


def save_tracking(tracking: dict) -> None:
    TRACKING_FILE.write_text(json.dumps(tracking, indent=2, sort_keys=True))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--report-file", default=None, help="Also write the report as markdown to this path")
    args = parser.parse_args()

    scraper_status = load_scraper_status()
    all_repos = state_repos()
    session_info = load_session_info()
    now = datetime.now()
    today_str = now.strftime("%Y-%m-%d")
    tracking = load_tracking()

    flagged_now = {}
    warning_trends = {}
    weekly_bill_counts = {}

    for i, code in enumerate(sorted(scraper_status.keys()), 1):
        print(f"[{i}/{len(scraper_status)}] {code}...", file=sys.stderr)

        repos = all_repos[code]  # the state's old repo + session pairs (jurisdictions.yml)
        new_bills_hist = merged([
            (fetch_raw(*r["data"].split("/", 1), ".windycivi/latest_timestamp_seen.txt") or {}).get("new_bills_seen")
            for r in repos])
        zero_days = find_zero_stretch(new_bills_hist, now)
        info = session_info.get(code)
        in_session = bool(info and info["status"] == "in")

        # For every state, not just flagged ones -- feeds the retired state status reference's
        # "Weekly Bill Count" column. A state with no histogram at all (never scraped,
        # or the .windycivi file doesn't exist yet) gets count 0 / days_with_data 0,
        # which is distinguishable from a real zero-bill week by days_with_data.
        recent_bill_days = sorted(new_bills_hist.keys())[-7:]
        weekly_bill_counts[code] = {
            "count": sum(new_bills_hist[d] for d in recent_bill_days),
            "days_with_data": len(recent_bill_days),
        }

        if code not in EXCEPTIONS and zero_days is not None and in_session and zero_days >= FLATLINE_THRESHOLD_DAYS:
            flagged_now[code] = {"zero_days": zero_days, "session": session_line(info)}

        wh_data = merged([fetch_raw(*r["scraper"].split("/", 1), ".windycivi/warning_history.json")
                          for r in repos if r["scraper"]])
        if wh_data:
            recent_days = sorted(wh_data.keys())[-7:]
            recent_total = sum(wh_data[d].get("warning_count", 0) for d in recent_days)
            if recent_total > 0:
                warning_trends[code] = {"last_7_days_total": recent_total, "days_with_data": len(recent_days)}

    new_flags = []
    still_open = []
    for code, details in flagged_now.items():
        if code in tracking:
            first_seen = tracking[code]["first_flagged"]
            days_known = (now - datetime.strptime(first_seen, "%Y-%m-%d")).days
            still_open.append((code, details, first_seen, days_known))
        else:
            tracking[code] = {"first_flagged": today_str}
            new_flags.append((code, details))

    resolved = [c for c in tracking if c not in flagged_now]
    for c in resolved:
        del tracking[c]

    save_tracking(tracking)
    WEEKLY_BILL_COUNTS_FILE.write_text(json.dumps(
        {"as_of": today_str, "states": weekly_bill_counts}, indent=2, sort_keys=True
    ))

    lines = [f"# Weekly scraper-health audit -- {today_str}", ""]
    lines.append(f"## NEW flatline flags ({len(new_flags)})")
    lines.append("")
    if new_flags:
        for code, d in new_flags:
            lines.append(f"- ⚠️ **{code}**: 0 new bills for {d['zero_days']} consecutive days")
            lines.append(f"  - {d['session']}")
    else:
        lines.append("None.")
    lines.append("")

    lines.append(f"## STILL OPEN flatline flags ({len(still_open)})")
    lines.append("")
    if still_open:
        for code, d, first_seen, days_known in still_open:
            lines.append(f"- ⚠️ **{code}**: known since {first_seen} ({days_known}d) -- still 0 new bills")
            lines.append(f"  - {d['session']}")
    else:
        lines.append("None.")
    lines.append("")

    if resolved:
        lines.append(f"## Resolved since last run ({len(resolved)})")
        lines.append("")
        lines.append(", ".join(resolved))
        lines.append("")

    lines.append("## Warning-count trend, last 7 recorded days (informational -- not auto-flagged)")
    lines.append("")
    for code, d in sorted(warning_trends.items(), key=lambda kv: -kv[1]["last_7_days_total"])[:15]:
        lines.append(f"- {code}: {d['last_7_days_total']} warnings across {d['days_with_data']} recorded days")
    lines.append("")
    lines.append(
        "Raw count is NOT severity -- high counts are often benign (NY's 22,000 was one "
        "fallback message) and low counts can be serious (DE's 459 was real vote-fetch "
        "failures). Read the actual `sample_warnings` in each state's "
        "`.windycivi/warning_history.json` before acting on this list."
    )

    report = "\n".join(lines)
    print("\n" + report)

    if args.report_file:
        Path(args.report_file).write_text(report)
        print(f"\nReport written to {args.report_file}", file=sys.stderr)


if __name__ == "__main__":
    main()
