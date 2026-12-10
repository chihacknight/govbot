"""Replay the auditor over past days from a saved history (used by the tests, and to check a rule
change against real days before it goes live).

A history is facts with every run as it finally ended (see fixtures/history.json).
facts_at() cuts it back to what GitHub showed at one moment: runs created later are left out, runs
that hadn't finished are still going, warning_history has only the days already written, and a
repo whose first run came later didn't exist yet.

    python3 replay.py fixtures/history.json audit-settings.example.yml 2026-10-02 2026-10-29
"""
import datetime as dt
import json
import sys

import yaml

from judge import iso, judge, ts


def facts_at(history, t, since=None):
    """`since`: leave out runs created before it (e.g. before the evidence for them begins)."""
    when = iso(t)
    repos = []
    for r in history["repos"]:
        runs = [run for run in r["runs"] if run["created_at"] <= when and (since is None or run["created_at"] >= since)]
        if not runs and r["runs"] and min(run["created_at"] for run in r["runs"]) > when:
            continue  # the repo didn't exist yet
        cut = []
        for run in runs:
            x = dict(run, known=False)
            if not (run.get("completed_at") and run["completed_at"] <= when):
                started = run.get("started_at") and run["started_at"] <= when
                x.update(status="in_progress" if started else "queued", conclusion=None,
                         completed_at=None, summary=None, summary_error=None)
            cut.append(x)
        done_days = {run["completed_at"][:10] for run in cut if run.get("completed_at")}
        wh = r.get("warning_history")
        if wh is not None:
            wh = {d: e for d, e in wh.items() if d < when[:10] or d in done_days}
        nbs = r.get("new_bills_seen")
        if nbs is not None:
            nbs = {d: n for d, n in nbs.items() if d <= when[:10]}
        fr = r.get("format_runs")
        if fr is not None:
            fr = [f for f in fr if f["created_at"] <= when]
        repos.append(dict(r, runs=cut, warning_history=wh, new_bills_seen=nbs, format_runs=fr, errors=[]))
    return {"now": when, "jurisdictions_error": None, "repos": repos}


def replay(history, settings_doc, start, end, hour=20, state=None, since=None):
    """Daily audits at `hour` UTC from start to end (dates, inclusive): [(time, state, report), ...]."""
    out = []
    t = dt.datetime.combine(start, dt.time(hour), tzinfo=dt.timezone.utc)
    stop = dt.datetime.combine(end, dt.time(hour), tzinfo=dt.timezone.utc)
    while t <= stop:
        state, rep = judge(facts_at(history, t, since), settings_doc, state, t)
        out.append((t, state, rep))
        t += dt.timedelta(days=1)
    return out


def render_days(history, settings_doc, start, end, dates, out_dir, since=None):
    """The messages of the given days (ISO dates), as the snapshots CI compares."""
    import render
    from pathlib import Path
    out = Path(out_dir)
    out.mkdir(parents=True, exist_ok=True)
    for t, _, rep in replay(history, settings_doc, start, end, since=since):
        day = t.date().isoformat()
        if day not in dates:
            continue
        for name, text in (("daily-log", render.daily_log(rep)), ("needs-you", render.needs_you(rep)),
                           ("weekly", render.weekly(rep))):
            path = out / f"{day}-{name}.md"
            if text:
                path.write_text(text)
            else:  # a message no longer posted shows as a deleted snapshot, here as in CI (#474's CI)
                path.unlink(missing_ok=True)


if __name__ == "__main__":
    hist = json.load(open(sys.argv[1]))
    doc = yaml.safe_load(open(sys.argv[2]))
    a, b = dt.date.fromisoformat(sys.argv[3]), dt.date.fromisoformat(sys.argv[4])
    for t, _, rep in replay(hist, doc, a, b, since=sys.argv[5] if len(sys.argv) > 5 else None):
        for it in rep["new_items"]:
            print(t.date(), "NEEDS YOU:", it["what"])
        for line in rep["fleet"]:
            print(t.date(), "FLEET:", line)
