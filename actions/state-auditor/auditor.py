#!/usr/bin/env python3
"""The state auditor, stage A: a daily log of what every running scraper did, and "needs you" items.

    auditor.py run   --settings audit-settings.yml --state state.json [--post] [--out DIR]
                     [--audit-time 23:37 --started-by hand|ida|backup]
    auditor.py judge --facts facts.json --settings ... --state ... --now 2026-12-05T20:00:00Z [--out DIR]

`run` fetches today's facts from GitHub (read-only towards every scraper and data repo), judges them
and writes daily-log.md, needs-you.md (only when something is new or back), weekly.md (Sundays), facts.json
and state.json into --out. With --post it also posts them as comments on the open issues labelled
`daily-log` and `needs-you` in --repo, and only then replaces --state, so a failed post leaves the
state as it was and the next run redoes the day. Without --post nothing is posted and --state is
left alone (a dry run). `judge` does the same from a saved facts file, offline.

A fixed audit time (Tamara, 12-10): Ida's cron starts the workflow at --audit-time, and GitHub's own schedule
is a backup that GitHub may start hours late. Each audit belongs to the day of the newest audit time (a backup
the next morning is still that day's audit, Sunday's weekly included). Ida's start and the backup skip a day
that already posted; a run started by hand always runs. When the backup runs the audit, the daily log says
whether Ida started one.
"""
import argparse
import datetime as dt
import json
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import yaml  # noqa: E402

import judge as judge_mod  # noqa: E402
import render  # noqa: E402
from github_api import ApiError, GitHub  # noqa: E402

# The first run (no state.json) reads this far back. Stage A needs only a few scheduled runs per repo;
# 30 days took ~1,120 API calls (2026-12-06), over the 1,000 an hour the auditor repo's GITHUB_TOKEN gets.
FIRST_RUN_DAYS = 7
# Ida's clock or GitHub's queue may start a run a little before the audit time: it still counts for that day.
EARLY = dt.timedelta(minutes=15)


def hhmm(text):
    """An --audit-time: HH:MM, UTC."""
    try:
        h, m = (int(x) for x in text.split(":"))
        dt.time(h, m)
    except ValueError:
        raise argparse.ArgumentTypeError(f"{text!r} isn't HH:MM (UTC)") from None
    return f"{h:02d}:{m:02d}"


def audit_start(now, audit_time):
    """The newest audit time at most EARLY after `now`: the start of the audit day `now` belongs to."""
    h, m = (int(x) for x in audit_time.split(":"))
    t = now.replace(hour=h, minute=m, second=0, microsecond=0)
    return t - dt.timedelta(days=1) if t - EARLY > now else t


def audit_day(now, audit_time=None):
    """The day an audit is for: today without a fixed time; with one, the day of the newest audit time, so a
    backup GitHub starts the next morning is still the day before's audit."""
    return (audit_start(now, audit_time) if audit_time else now).date().isoformat()


def already_done(state, day, started_by):
    """Ida's start and GitHub's backup schedule post once a day; a run started by hand always runs."""
    return started_by in ("ida", "backup") and bool(state) and state.get("audit_day") == day


def backup_note(api, repo, now, audit_time):
    """The daily log's line when GitHub's backup schedule runs the audit: did Ida start one, and how did it end?"""
    start = audit_start(now, audit_time)
    since = start - EARLY
    head = (f"**Started by:** GitHub's backup schedule at {now:%m-%d %H:%M} UTC, as no audit had posted for "
            f"{start.date().isoformat()}")
    try:
        runs = api.get(f"repos/{repo}/actions/runs?event=workflow_dispatch&created=>={since.date().isoformat()}"
                       f"&per_page=50")["workflow_runs"]
    except (ApiError, KeyError, TypeError) as e:
        return f"{head}. Couldn't check whether Ida started it at {audit_time} UTC ({e})."
    runs = sorted((r for r in runs if judge_mod.ts(r["created_at"]) >= since), key=lambda r: r["created_at"])
    if not runs:
        return f"{head}: Ida didn't start it at {audit_time} UTC (no run started by hand since then)."
    listed = "; ".join(f"{r['created_at'][11:16]} UTC, {r.get('conclusion') or r['status']} ({r['html_url']})"
                       for r in runs)
    return f"{head}. Started by Ida or by hand since {audit_time} UTC, none posted: {listed}."


def load_json(path):
    p = Path(path)
    return json.loads(p.read_text()) if p.exists() and p.read_text().strip() else None


def load_settings(path):
    p = Path(path)
    if not p.exists():
        return None, [f"{path} not found: every setting at its default"]
    try:
        return yaml.safe_load(p.read_text()), []
    except yaml.YAMLError as e:
        return None, [f"{path} unreadable ({e}): every setting at its default"]


def outputs(facts, settings_doc, settings_errors, state, now, day=None, note=None, started_by=None, audit_repo=None):
    new_state, rep = judge_mod.judge(facts, settings_doc, state, now, day=day, started_by=started_by,
                                     audit_repo=audit_repo)
    rep["settings_problems"] = settings_errors + rep["settings_problems"]
    rep["started_note"] = note
    return new_state, rep, {"daily-log.md": render.daily_log(rep), "needs-you.md": render.needs_you(rep),
                            "weekly.md": render.weekly(rep)}


def write(out_dir, facts, new_state, texts):
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    (out / "facts.json").write_text(json.dumps(facts, indent=1, sort_keys=True) + "\n")
    (out / "state.json").write_text(json.dumps(new_state, indent=1, sort_keys=True) + "\n")
    for name, text in texts.items():
        path = out / name
        if text is None:
            path.unlink(missing_ok=True)
        else:
            path.write_text(text)


def issue_number(api, repo, label):
    issues = [i for i in api.get(f"repos/{repo}/issues?labels={label}&state=open&per_page=10")
              if "pull_request" not in i]
    if len(issues) != 1:
        raise SystemExit(f"❌ {repo}: expected one open issue labelled `{label}`, found {len(issues)}")
    return issues[0]["number"]


def post(api, repo, texts):
    """Comments only (an edited issue body notifies nobody; a comment reaches Slack)."""
    log_issue, needs_issue = issue_number(api, repo, "daily-log"), issue_number(api, repo, "needs-you")
    # The daily log goes last: if a post fails and the day is redone, the log (which pings Slack)
    # has not been posted yet, so it isn't repeated.
    for name in ("needs-you.md", "weekly.md"):
        if texts[name]:
            api.post(f"repos/{repo}/issues/{needs_issue}/comments", {"body": texts[name]})
    api.post(f"repos/{repo}/issues/{log_issue}/comments", {"body": texts["daily-log.md"]})


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("run", "judge"):
        p = sub.add_parser(name)
        p.add_argument("--settings", required=True)
        p.add_argument("--state", required=True)
        p.add_argument("--out", default="audit-out")
        p.add_argument("--now", help="ISO time to judge as (default: now)")
        p.add_argument("--audit-time", type=hhmm, help="HH:MM UTC when Ida starts the audit each day (a fixed time)")
        if name == "run":
            p.add_argument("--post", action="store_true", help="post the comments, then replace --state")
            p.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY"), help="where the issues are")
            p.add_argument("--started-by", choices=("hand", "ida", "backup"), default="hand",
                           help="ida / backup (GitHub's schedule): skip a day that already posted")
        else:
            p.add_argument("--facts", required=True)
    a = ap.parse_args(argv)

    now = judge_mod.ts(a.now) if a.now else dt.datetime.now(dt.timezone.utc).replace(microsecond=0)
    state = load_json(a.state)
    day = audit_day(now, a.audit_time)
    note = None
    if a.cmd == "run" and already_done(state, day, a.started_by):
        who = "Ida's daily start" if a.started_by == "ida" else "GitHub's backup schedule"
        msg = (f"Skipped ({who}): the audit for {day} already posted (last audit "
               f"{(state.get('last_run') or '?')[:16].replace('T', ' ')} UTC). Nothing posted, state.json unchanged.")
        print(msg)
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a") as f:
                f.write(msg + "\n")
        return 0
    settings_doc, settings_errors = load_settings(a.settings)
    if a.cmd == "judge":
        facts = load_json(a.facts)
    else:
        from fetch import fetch_facts
        api = GitHub(os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN"))
        since = (judge_mod.ts(state["last_run"]) - dt.timedelta(days=3)) if state and state.get("last_run") \
            else now - dt.timedelta(days=FIRST_RUN_DAYS)
        known = judge_mod.known_ids(state, now)
        facts = fetch_facts(api, now, judge_mod.iso(since), known, previous=judge_mod.previous_repos(state),
                            set_aside_seen=judge_mod.set_aside_seen(state))
        if a.started_by == "backup" and a.audit_time:
            note = backup_note(api, a.repo, now, a.audit_time) if a.repo else \
                "**Started by:** GitHub's backup schedule (no --repo, so whether Ida started it wasn't checked)."
        print(f"GitHub API calls: {api.calls}", file=sys.stderr)
    new_state, rep, texts = outputs(facts, settings_doc, settings_errors, state, now,
                                    day=day if a.audit_time else None, note=note,
                                    started_by=getattr(a, "started_by", None) if a.audit_time else None,
                                    audit_repo=getattr(a, "repo", None))
    write(a.out, facts, new_state, texts)
    print(texts["daily-log.md"])
    for name in ("needs-you.md", "weekly.md"):
        if texts[name]:
            print(texts[name])
    if a.cmd == "run" and a.post:
        if not a.repo:
            raise SystemExit("❌ --post needs --repo (or GITHUB_REPOSITORY)")
        try:
            post(api, a.repo, texts)
        except ApiError as e:
            raise SystemExit(f"❌ posting to {a.repo} failed ({e}); state.json left as it was")
        Path(a.state).write_text((Path(a.out) / "state.json").read_text())
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(texts["daily-log.md"] + "\n" + (texts["needs-you.md"] or "") + (texts["weekly.md"] or ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
