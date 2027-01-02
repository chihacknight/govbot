"""Judge one day's facts: (facts, settings, yesterday's state, now) -> (today's state, report).

Pure: no network, no clock, no randomness, so the same inputs always give the same output and a
past day can be replayed. The rules are the ones settled for stage A (briefs/auditor-stage-a.md in
Tamara's notes; build plan decisions 5-8):

- A run is read from its own summary artifact first; warning_history.json only when the artifact is
  gone and exactly one run finished that UTC day (it keeps one entry per day, so a late run can
  overwrite the next day's). Nothing reads as fine without evidence: no result = "unknown".
- Streaks count scheduled runs only (a same-day manual rerun replays that day's cached pages).
  Counting is by runs, not calendar days: a day without a run neither adds to a streak nor resets it.
- A failed run's cause is read from its log (cause.py): the last exception line. A day on which
  `fleet_min_states` distinct states fail with the same cause is one fleet item. Only a confirmed shared cause
  (an exception) keeps those failures out of the states' streaks; failures grouped without one (unread logs,
  the same way of failing) still count in each state's streak (Tamara, 12-10). Failures with different causes
  on the same day are each their own state's problem, and count in its streak (12-08: AK 34, NY 2025-2026 and WI 2025 failed for
  three different reasons and were wrongly called one fleet problem).
- A day GitHub dropped for every expected repo is one fleet line, never "needs you".
"""
import datetime as dt
import hashlib
import re
from collections import Counter, defaultdict

import cause as cause_mod
import settings as settings_mod
from fetch import (RELABELS_DIR, RENAMES_FILE, RENAMES_READ, RETURNS_FILE, RETURNS_READ, _cap as _code,
                   patch_fetched)

LIMIT_LINE = ("Limit: these checks catch what *we* lose (runs, updates, bills), not what the OpenStates "
              "scraper never collects. A quiet line means \"no problem this auditor can detect\", never \"verified\".")

# failure_type (actions/scrape/scrape.sh) in plain words.
FAILURE_WORDS = {
    "NONE": "",
    "N1_ACTIVE_BLOCK": "the site refused the connection",
    "N3_ACTIVE_BLOCK": "the site reset the connection",
    "H1_ACTIVE_BLOCK": "the site answered 403 Forbidden",
    "N4_DNS_FAILURE": "the site's address didn't resolve",
    "H3_RATE_LIMITED": "rate-limited by the site (429)",
    "N2_CONNECTIVITY": "connection timed out or dropped",
    "H4_SERVER_DOWN": "the site was down (server errors)",
    "S6_VALIDATION": "the scraper's output failed validation",
    "H2_AUTH_FAILURE": "the site refused access (401)",
    "S1_OUT_OF_SESSION": "the scrape returned nothing",
    "S2_OUT_OF_SESSION": "the scrape found no matching files",
    "S3_SESSION_CONFIG": "the scraper doesn't know this session",
    "S7_SESSION_LISTED_UNKNOWN": "the site lists a session the scraper doesn't know yet (a new session?)",
    "S4_SITE_STRUCTURE": "the scraper hit a KeyError (site layout changed?)",
    "S5_SITE_STRUCTURE": "the scraper hit a ValueError/IndexError (site layout changed?)",
    "I1_NO_IMAGE": "the scraper's Docker image couldn't be pulled",
    "P1_SHRINKING_OUTPUT": "the scrape returned fewer bills than are saved, so nothing was committed",
    "UNKNOWN": "error not recorded",
}
SKIP_LINE = re.compile(r"Bill (.+?) did not scrape due to")
PENDING = {"queued", "in_progress", "waiting", "pending", "requested"}
FAILED_CONCLUSIONS = {"failure", "cancelled", "timed_out", "startup_failure", "action_required"}
EMPTY_SCRAPE = "the scrape saved no bills (0 bills, though the run reads as a fresh scrape)"
KEEP_DAYS = 120   # verdicts kept in state.json (streaks can run for months: VI, GU)
IDA_CLOCK_DAYS = 2  # backup-run audit days in a row before "Ida hasn't started the audit" needs you
RETRY_HOURS = 48  # a run whose summary or failed-job log couldn't be read is retried for this long
# The judge's own time limits, in the frozen 2027 settings (settings.FROZEN_SHA256)
LATE_CONSTANTS = {"IDA_CLOCK_DAYS": IDA_CLOCK_DAYS, "RETRY_HOURS": RETRY_HOURS}
DETAIL_DAYS = 7   # older verdicts keep only what streaks need


def ts(s):
    return dt.datetime.strptime(s, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=dt.timezone.utc)


def iso(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def hours(a, b):
    return (b - a).total_seconds() / 3600


def words(failure_type):
    if failure_type is None:
        return "result not recorded"
    return FAILURE_WORDS.get(failure_type, f"failure type {failure_type}")


# ---------------------------------------------------------------- reading one run

def read_run(run, wh, wh_day_counts, now, cfg, wh_failed=False):
    """A verdict for one run. `final` is False while the run is still going (judged again next time),
    and for a while when an input couldn't be read (`wh_failed`: warning_history.json raised)."""
    v = {"id": run["id"], "event": run["event"], "scheduled": run["event"] == "schedule",
         "created_at": run["created_at"], "completed_at": run.get("completed_at"),
         "html_url": run.get("html_url"), "runner_name": run.get("runner_name"),
         "result": None, "reason": "", "via": "run", "final": True,
         "bills_before": None, "bills_after": None, "counts_recorded": None,
         "skipped": [], "skips_truncated": False, "proxy_hours": None}
    created = ts(run["created_at"])
    if run["status"] in PENDING:
        age = hours(created, now)
        v["final"] = False
        v["waiting_self_hosted"] = bool(run.get("waiting_self_hosted"))
        if age > cfg["stuck_run_hours"]:
            v["result"] = "stuck"
            v["cause"] = "stuck"
            v["reason"] = f"{run['status'].replace('_', ' ')} for {age:.0f} h"
        else:
            v["result"] = "running" if run["status"] == "in_progress" else "queued"
            v["reason"] = f"{v['result']} for {age:.1f} h"
        return v
    conclusion = run.get("conclusion")
    if conclusion in ("skipped", "neutral"):
        v["result"], v["reason"] = "skipped", f"run {conclusion}"
        return v
    s = run.get("summary")
    if s:
        v["via"] = "summary"
        ft = s.get("failure_type")
        fresh = "Fresh scrape" in (s.get("source") or "")
        v["bills_before"], v["bills_after"] = s.get("distinct_bills_before"), s.get("distinct_bills_after")
        if run.get("data_bills_before") is not None and v["bills_before"] is not None:
            # A manual run's "before" is the data repo's count (fetch.py): the summary's is the scraper repo's
            # last commit, which a seeded data repo doesn't match (12-10: NY 14,647 there, 25,503 in the data).
            v["bills_before"] = run["data_bills_before"]
        elif run.get("fetch_failed") and hours(created, now) < RETRY_HOURS:
            # The data repo's count raised (not the deliberate refusal): don't keep the scraper's "before" for
            # good. Not final, so the next audit reads it all again; after RETRY_HOURS the scraper's stays.
            v["final"] = False
            v["reason"] = "the data repo's bill count couldn't be read; read again next audit"
        v["counts_recorded"] = s.get("bills") is not None
        errors = s.get("errors") or []
        v["skipped"] = [m.group(1) for e in errors for m in [SKIP_LINE.search(e)] if m]
        v["skipped"] += [str(x) for x in s.get("skipped_items") or []]
        # scrape.sh keeps only the first 5 error / skipped lines; the counts are the totals.
        v["skips_truncated"] = bool(v["skipped"]) and (
            (s.get("error_count") or 0) > len(errors) or (s.get("skipped_count") or 0) > len(s.get("skipped_items") or []))
        if conclusion in FAILED_CONCLUSIONS:
            v["result"] = "failed"
            v["reason"] = words(ft) if ft and ft != "NONE" else "the run failed after the scrape"
            v["cause"] = _cause(run, conclusion, ft)
            line = (run.get("failure") or {}).get("line")
            if line:
                v["reason"] += f": {cause_mod.code(cause_mod.short(line))}"
            elif not (ft and ft != "NONE"):
                v["reason"] += " (see its log)"
        elif fresh and ft == "NONE" and s.get("distinct_bills_after") == 0:
            # 12-12, CA 20252026: os-update failed ("no objects returned from CABillScraper"), scrape-ca.sh kept
            # the 4 jurisdiction and organization files, and the summary said "Fresh scrape", NONE, 0 bills,
            # every day since 12-08. A real scrape with no bills fails in OpenStates itself, so 0 is never fine.
            v["result"], v["reason"] = "not_updated", EMPTY_SCRAPE
        elif fresh and ft == "NONE":
            v["result"] = "updated"
        else:
            v["result"] = "not_updated"
            reason = words(ft) if ft != "NONE" else "fell back to the last data"
            if not fresh and ft != "NONE":
                reason += "; kept the last data"
            v["reason"] = reason
    else:
        day = (run.get("completed_at") or run["created_at"])[:10]
        entry = wh.get(day) if (wh and wh_day_counts.get(day) == 1) else None
        if conclusion in FAILED_CONCLUSIONS:
            v["result"] = "failed"
            v["cause"] = _cause(run, conclusion, None)
            base = {"cancelled": "cancelled", "timed_out": "timed out"}.get(conclusion) or _failure_words(run.get("failure"))
            if entry and entry.get("failure_type") not in (None, "NONE"):
                v["via"] = "warning_history"
                base += f" ({words(entry['failure_type'])})"
            v["reason"] = base
        elif entry is not None:
            v["via"] = "warning_history"
            ft = entry.get("failure_type")
            if ft == "NONE":
                v["result"] = "updated"
            elif ft is None:
                v["result"], v["reason"] = "unknown", "result not recorded (no failure_type that day)"
            else:
                v["result"], v["reason"] = "not_updated", words(ft)
        else:
            v["result"] = "unknown"
            why = run.get("summary_error") or "no summary"
            if wh_failed:
                why += "; warning_history.json couldn't be read"
            elif wh is not None and wh_day_counts.get(day, 0) > 1:
                why += f"; {wh_day_counts[day]} runs finished {day}, so warning_history can't tell them apart"
            v["reason"] = f"result unknown ({why})"
            if (run.get("fetch_failed") or wh_failed) and hours(created, now) < RETRY_HOURS:
                v["final"] = False  # a read failed, not the run: try again on the next audit
    if conclusion == "failure" and (run.get("failure") or {}).get("retry") and hours(created, now) < RETRY_HOURS:
        # Its log couldn't be read. The verdict is final (a failure counts in the streak at once, and is
        # shown once); fetch.py reads the log again until then, and only the cause is refreshed.
        v["log_retry_until"] = iso(created + dt.timedelta(hours=RETRY_HOURS))
    if cfg["report_proxy_use"] and run.get("jobs_failed"):
        v["proxy_unread"] = True  # runner and times unknown: its proxy time can't be counted
    if cfg["report_proxy_use"] and v["runner_name"] and not v["runner_name"].startswith("ida") \
            and run.get("started_at") and run.get("completed_at"):
        v["proxy_hours"] = round(hours(ts(run["started_at"]), ts(run["completed_at"])), 2)
    return v


def previous_repos(state):
    """Scraper repos the last audits checked, or that still have an item (open, cleared or closed): fetch.py asks
    GitHub whether any of them was renamed. Items count too, so a rename the auditor missed once (a failed read,
    or an audit before this check) is still found on a later audit."""
    state = state or {}
    out = set(state.get("repos") or {})
    for book in ("items", "cleared", "closed"):
        out |= {it["repo"] for it in (state.get(book) or {}).values() if it.get("repo")}
    return sorted(out)


def _carry_renames(facts, verdicts, items, cleared, closed, reported_bills):
    """A scraper repo GitHub renamed is the same repo, with the same runs (12-12: GU, PA and VI's open problems
    under `<st>-legislation`). Its verdicts, items and reported new bills move to the new name, so a problem
    stays open with its start (not closed as "no longer checked", then opened again as new) and no run or new
    bill is reported twice. Returns {old: new} for the renames applied."""
    listed = {r["scraper"] for r in facts.get("repos") or []}
    moved = {o: n for o, n in (facts.get("renamed") or {}).items() if n in listed and o not in listed}
    for old, new in moved.items():
        if old in verdicts:
            verdicts[new] = {**verdicts.pop(old), **verdicts.get(new, {})}
        if old in reported_bills:
            mine = reported_bills.setdefault(new, {})
            for day, n in reported_bills.pop(old).items():
                mine[day] = max(int(n), int(mine.get(day, 0)))
        for book in (items, cleared, closed):
            for k in [k for k, it in book.items() if it.get("repo") == old]:
                it = book.pop(k)
                book.setdefault(k.replace(old, new), dict(it, repo=new, renamed_from=old))
    return moved


def known_ids(state, now):
    """Run ids already judged, by repo: fetch.py doesn't read them again. A failed run whose log couldn't
    be read is left out until its log_retry_until, so its log is read again (review #464, 1)."""
    return {repo: [int(i) for i, v in vs.items()
                   if v.get("final") and not (v.get("log_retry_until") and ts(v["log_retry_until"]) > now)]
            for repo, vs in ((state or {}).get("verdicts") or {}).items()}


def _refresh_cause(old, v):
    """A saved failure whose log was read again: only its cause and words change; it isn't shown again."""
    new = dict(old, cause=v.get("cause", old.get("cause")), reason=v["reason"])
    new.pop("log_retry_until", None)
    if v.get("log_retry_until"):
        new["log_retry_until"] = v["log_retry_until"]
    return new


def _cause(run, conclusion, ft):
    """The cause key two failed runs must share to be one fleet problem (cause.py)."""
    if conclusion in ("cancelled", "timed_out"):
        return conclusion.replace("_", " ")
    failure = run.get("failure")
    if (failure or {}).get("line") or not (ft and ft != "NONE"):
        return cause_mod.cause_key(failure)
    return f"failure type {ft}"


def _failure_words(failure):
    """A failed run with no summary, in words: its last exception line, or why there is none."""
    if failure is None:
        return "failed before recording a result (its log wasn't read)"
    if failure.get("line"):
        return cause_mod.code(cause_mod.short(failure["line"]))
    if failure.get("no_failed_job"):
        return ("failed, but none of its jobs concluded \"failure\" (one may have been cancelled, e.g. by "
                "timeout-minutes), so there's no failed job's log to read")
    if failure.get("no_failed_step"):
        return ("failed, but no step of its failed job concluded \"failure\" (the runner may have lost contact), "
                "so its log wasn't searched")
    if failure.get("log_error"):
        return f"failed before recording a result (log not read: {failure['log_error']})"
    if failure.get("step"):
        return f"failed in step \"{failure['step']}\", with no exception in its log"
    return "failed before recording a result"


OLD_FLEET_KEY = "fleet:failing"  # the one fleet item, grouped by day alone, before causes were read


def _migrate_causes(verdicts, items, cleared):
    """State saved before failure causes were read (review #464, 8): its failed verdicts' logs were never
    read, so their cause is "log not read" (grouped by day, never a confirmed cause, as before), and the
    old fleet item becomes that cause's item, keeping its start, marked `migrated_from` so its closing
    can be explained (and no other item's)."""
    for vs in verdicts.values():
        for rid, v in vs.items():
            if v.get("result") == "failed" and "cause" not in v:
                vs[rid] = dict(v, cause=cause_mod.UNREAD)
            # Saved before EMPTY_SCRAPE: a fresh scrape with 0 bills read as "updated" (CA 20252026, 12-08 on).
            if v.get("result") == "updated" and v.get("via") == "summary" and v.get("bills_after") == 0:
                vs[rid] = dict(v, result="not_updated", reason=EMPTY_SCRAPE)
    new = fleet_key(cause_mod.UNREAD)
    for d in (items, cleared):
        if OLD_FLEET_KEY in d:
            d.setdefault(new, dict(d.pop(OLD_FLEET_KEY), migrated_from=OLD_FLEET_KEY))


def slim(v):
    # reason and html_url stay: the "stale:" and "unknown:" items read them from the newest bad run.
    # cause stays: fleet days are grouped by it.
    return {k: v.get(k) for k in ("id", "event", "scheduled", "created_at", "result", "final", "reason", "html_url",
                                  "cause")}


# ---------------------------------------------------------------- schedules

def daily_cron(expr):
    """(minute, hour) for a plain daily cron 'M H * * *'; None for anything else."""
    parts = str(expr).split()
    if len(parts) == 5 and parts[2:] == ["*", "*", "*"] and parts[0].isdigit() and parts[1].isdigit():
        return int(parts[0]), int(parts[1])
    return None


def _cron_field(text, lo, hi):
    """The values of one cron field ("*", "5", "1-5", "*/15", "1,15", "0-30/10"), or None if it doesn't read."""
    out = set()
    for part in text.split(","):
        rng, _, step = part.partition("/")
        if not (step.isdigit() or step == "") or step == "0":
            return None
        if rng == "*":
            a, b = lo, hi
        elif "-" in rng:
            a, _, b = rng.partition("-")
            if not (a.isdigit() and b.isdigit()):
                return None
            a, b = int(a), int(b)
        elif rng.isdigit():
            a = b = int(rng)
            if step:
                b = hi
        else:
            return None
        if not lo <= a <= b <= hi:
            return None
        out.update(range(a, b + 1, int(step or 1)))
    return out


def cron_next(expr, after, days=400):
    """The first time after `after` (UTC) that a 5-field cron names, or None if it doesn't read or names none
    within `days`. Day of month and day of week are either-or when both are set, as in cron."""
    parts = str(expr).split()
    if len(parts) != 5:
        return None
    fields = [_cron_field(p, lo, hi) for p, (lo, hi) in zip(parts, ((0, 59), (0, 23), (1, 31), (1, 12), (0, 7)))]
    if None in fields:
        return None
    minutes, hours_, dom, months, dow = fields
    dow = {d % 7 for d in dow}  # 7 is Sunday too
    dom_any, dow_any = parts[2].startswith("*"), parts[4].startswith("*")  # "*/2" too, as cron reads it
    start = after.replace(second=0, microsecond=0) + dt.timedelta(minutes=1)
    for i in range(days + 1):
        day = (start + dt.timedelta(days=i)).date()
        on_dom, on_dow = day.day in dom, (day.isoweekday() % 7) in dow
        if day.month not in months or not ((on_dom and on_dow) if dom_any or dow_any else (on_dom or on_dow)):
            continue
        for h in sorted(hours_):
            for m in sorted(minutes):
                t = dt.datetime(day.year, day.month, day.day, h, m, tzinfo=dt.timezone.utc)
                if t >= start:
                    return t
    return None


def run_allowance(cron, last, cfg):
    """Hours a missed-run limit waits beyond a daily schedule's: 0 for a daily cron; for a longer one (CA 2025-26
    monthly), the hours from its last scheduled run to its next slot, less a day. `run_interval_hours` only for a
    cron that can't be read (0: the daily limits). So the limits count from when the next run was due."""
    due = cron_next(cron, last)
    if due:
        return max(0.0, hours(last, due) - 24.0)
    return max(0.0, (cfg.get("run_interval_hours") or 0) - 24.0)


def dropped_slots(cron, scheduled_created, now, max_delay_h, days=8):
    """Scheduled days with no run, by matching each run to the earliest open slot it can belong to
    (a run can't name its day; GitHub created them up to ~24 h late in Dec 2026)."""
    mh = daily_cron(cron)
    if not mh or not scheduled_created:
        return []
    runs = sorted(scheduled_created)
    first = runs[0] - dt.timedelta(hours=max_delay_h)
    start = max(now - dt.timedelta(days=days), first)
    slot = start.replace(hour=mh[1], minute=mh[0], second=0, microsecond=0)
    if slot < start:
        slot += dt.timedelta(days=1)
    slots = []
    while slot <= now:
        slots.append(slot)
        slot += dt.timedelta(days=1)
    taken = set()
    for t in runs:
        for i, s in enumerate(slots):
            if i not in taken and s <= t <= s + dt.timedelta(hours=max_delay_h):
                taken.add(i)
                break
    return [s for i, s in enumerate(slots) if i not in taken and s + dt.timedelta(hours=max_delay_h) <= now]


# ---------------------------------------------------------------- the audit

def judge(facts, settings_doc, state, now, day=None, started_by=None, audit_repo=None):
    """`day`: the day this audit is for (auditor.audit_day; a backup run the next morning is still the day
    before's audit). Headings and Sunday's weekly go by it; everything else by `now`.
    `started_by`: with a fixed audit time, who started this run (ida, backup or hand); `audit_repo` is where."""
    now_s = iso(now)
    fixed_day = day  # only an audit with a fixed time records its day (a run before the switch must not use it up)
    # Its own name: `day` is a loop variable further down (new bills per day), which once overwrote it (#474's CI).
    audit_day = day or now.date().isoformat()
    state = state or {}
    prev_run = state.get("last_run")
    window_start = ts(prev_run) if prev_run else now - dt.timedelta(hours=24)
    verdicts = {k: dict(v) for k, v in (state.get("verdicts") or {}).items()}  # repo -> {run id: verdict}
    items = {k: dict(v) for k, v in (state.get("items") or {}).items()}
    cleared = {k: dict(v) for k, v in (state.get("cleared") or {}).items()}
    # Items whose repo left jurisdictions.yml: closed as "no longer checked", never shown as cleared.
    closed = {k: dict(v) for k, v in (state.get("closed") or {}).items()}
    reported_bills = {k: dict(v) for k, v in (state.get("new_bills_reported") or {}).items()}
    fleet_dropped_reported = set(state.get("fleet_dropped_reported") or [])
    glob, _ = settings_mod.resolve(settings_doc, "__fleet__", None, "")
    _migrate_causes(verdicts, items, cleared)
    renamed = _carry_renames(facts, verdicts, items, cleared, closed, reported_bills)

    settings_sha = settings_mod.frozen_sha(settings_doc, LATE_CONSTANTS)
    report = {"now": now_s, "day": audit_day, "first_run": prev_run is None, "repos_checked": 0, "unreadable": [],
              "jurisdictions_error": facts.get("jurisdictions_error"),
              "settings_problems": settings_mod.check(settings_doc), "cron_mismatches": [],
              # None: the live settings are the frozen 2027 set; else their sha256 (a new test period)
              "settings_not_frozen": None if settings_sha == settings_mod.FROZEN_SHA256 else settings_sha,
              "fallback_reads": 0, "runs": [], "manual_only": [], "schedule_off": [],
              "new_bills": [], "format_ran": [], "format_failed": [], "format_running": [],
              "format_not_run": [], "bills_unreadable": [], "bills_no_record": [], "run_problems": [], "fleet": [],
              "separate_failures": [], "possibly_shared": [],
              "proxy": [], "heads_up": [], "new_items": [], "back_items": [], "cleared_today": [], "open_items": [], "weekly": None,
              # Inputs that failed: their sections say "not checked", never a quiet result.
              "runs_not_checked": [], "bills_not_checked": [], "proxy_not_checked": [], "cron_not_checked": [],
              # Repos added to / removed from jurisdictions.yml since the last run, and the items closed with them.
              "list_added": [], "list_removed": [], "closed_items": [], "list_first": None,
              # Listed in jurisdictions.yml, but its scraper repo doesn't exist yet: one line, never a failure.
              "not_created": [],
              "renamed": [],
              # Patched scrapers (our fix, until upstream releases it) and the ones staying local: the weekly section.
              "patched": [], "local": []}

    repos = facts.get("repos") or []
    jur_error = facts.get("jurisdictions_error")
    listed = {r["scraper"]: r["name"] for r in repos}
    # The list the last run checked. With none saved (a state from before this, or the first run), today's
    # list is saved and nothing is compared: the repos a state holds verdicts for include sessions archived
    # days ago, which would be named as removed "since the last run" (review #467, 1).
    prev_listed = state.get("repos")
    if prev_listed is None and not jur_error:
        report["list_first"] = len(listed)
    if prev_listed is not None and not jur_error:
        # A renamed repo is neither added nor removed: it's named once, as renamed (_carry_renames).
        report["renamed"] = [(prev_listed.get(o, o), listed[n]) for o, n in sorted(renamed.items())]
        before = {renamed.get(k, k) for k in prev_listed}
        report["list_added"] = sorted(n for k, n in listed.items() if k not in before)
        rename_unread = facts.get("rename_errors") or {}  # not removed until we know it wasn't renamed
        report["list_removed"] = sorted(n for k, n in prev_listed.items()
                                        if k not in listed and k not in renamed and k not in rename_unread)
    cfgs, srcs, current, fresh_final = {}, {}, {}, {}
    unreadable = set()
    # Whether a repo that left the list was renamed couldn't be read: its items stay as they are, not closed.
    for old, e in sorted((facts.get("rename_errors") or {}).items()):
        unreadable.add(old)
        report["unreadable"].append(f"{(prev_listed or {}).get(old, old)}: whether it was renamed: {e}")
    for r in repos:
        key = r["scraper"]
        cfgs[key], srcs[key] = settings_mod.resolve(settings_doc, r["state"], r["session"], r["runner"])
        if r.get("not_created") and not verdicts.get(key):  # listed before its repo is made: named once, nothing read
            report["not_created"].append(r["name"])
            unreadable.add(key)  # an item it had stays as it was
            continue
        if r.get("not_created"):  # runs judged before, now no repo (deleted, made private): unreadable, never quiet
            r = dict(r, errors=list(r.get("errors") or []) + [
                "scraper repo: HTTP 404 (its runs were judged before: deleted, renamed or made private?)",
                "run history: not read (no scraper repo)"])
        report["unreadable"] += [f"{r['name']}: {e}" for e in r.get("errors") or []]
        if r["schedule"] != "manual":
            if r.get("cron_live") is None:
                report["cron_not_checked"].append(r["name"])
            elif r["schedule"] not in r["cron_live"]:
                report["cron_mismatches"].append(f"{r['name']}: live `{', '.join(r['cron_live']) or 'no cron'}`, "
                                                 f"jurisdictions.yml `{r['schedule']}`")
        if any(e.startswith("run history") for e in r.get("errors") or []):
            unreadable.add(key)  # skipped today; its open items stay as they are
            report["runs_not_checked"].append(r["name"])
            report["bills_not_checked"].append(r["name"])
            if cfgs[key]["report_proxy_use"]:
                report["proxy_not_checked"].append(r["name"])
            continue
        report["repos_checked"] += 1
        wh_failed = any(e.startswith("warning_history") for e in r.get("errors") or [])
        wh = r.get("warning_history") or {}
        day_counts = defaultdict(int)
        for run in r["runs"]:
            if run["status"] == "completed":
                day_counts[(run.get("completed_at") or run["created_at"])[:10]] += 1
        known = verdicts.setdefault(key, {})
        cur, new = [], []
        for run in r["runs"]:
            rid = str(run["id"])
            if rid in known and known[rid].get("final"):
                if known[rid].get("log_retry_until") and not run.get("known"):  # its log, read again
                    known[rid] = _refresh_cause(known[rid], read_run(run, wh, day_counts, now, cfgs[key], wh_failed))
                continue
            v = read_run(run, wh, day_counts, now, cfgs[key], wh_failed)
            if v["via"] == "warning_history":
                report["fallback_reads"] += 1
            if v["final"]:
                known[rid] = v
                new.append(v)
            else:
                cur.append(v)
        current[key], fresh_final[key] = cur, new

    # Fleet days: a UTC day on which fleet_min_states distinct states had a scheduled run fail with the
    # same cause. A verdict judged before causes were read is "log not read" (_migrate_causes): grouped by
    # day, and the fleet line says the shared cause isn't confirmed.
    failed_by_day = defaultdict(lambda: defaultdict(set))  # day -> cause -> {(state, repo name)}
    failed_any = defaultdict(set)                          # day -> {(state, repo name)}
    for r in repos:
        key = r["scraper"]
        if key in unreadable:
            continue
        for v in list(verdicts.get(key, {}).values()) + current.get(key, []):
            if v["scheduled"] and v["result"] in ("failed", "stuck"):
                failed_any[v["created_at"][:10]].add((r["state"], r["name"]))
                if v.get("cause"):
                    failed_by_day[v["created_at"][:10]][v["cause"]].add((r["state"], r["name"]))
    fleet_groups = {d: {c: sorted(n for _, n in who) for c, who in by_cause.items()
                        if len({st for st, _ in who}) >= glob["fleet_min_states"]}
                    for d, by_cause in failed_by_day.items()}
    fleet_groups = {d: g for d, g in fleet_groups.items() if g}
    fleet_keys = {(d, c) for d, g in fleet_groups.items() for c in g}
    # Only a confirmed shared cause (an exception, cause.specific) takes a day out of each state's streak: it is
    # counted once, as the fleet's. A grouping by day ("log not read") or by a generic way of failing isn't shown
    # to be one problem, so each failure still counts in its own state's streak, however long the grouping
    # (Tamara, 12-10: AK, NY and WI failed 12-07/08/09, and an unconfirmed 12-07/08 grouping kept all three out
    # of "needs you"; since #464 such a grouping means unread logs or a generic failure, where a per-state
    # problem is most likely to hide).
    streak_skip = {(d, c) for d, c in fleet_keys if cause_mod.specific(c)}

    candidates = {}

    def candidate(key, **kw):
        candidates[key] = kw

    any_scheduled = defaultdict(int)
    for r in repos:
        for v in verdicts.get(r["scraper"], {}).values():
            if v["scheduled"]:
                any_scheduled[v["created_at"][:10]] += 1

    ida_waiting = []
    missed = {}
    for r in repos:
        key, name, cfg, src = r["scraper"], r["name"], cfgs[r["scraper"]], srcs[r["scraper"]]
        if key in unreadable:
            continue
        seq = sorted((v for v in verdicts.get(key, {}).values()
                      if v["scheduled"] and v["result"] not in ("skipped",)), key=lambda v: v["created_at"])
        stuck = [v for v in current.get(key, []) if v["result"] == "stuck"]
        seq += [v for v in stuck if v["scheduled"]]

        # Streak, walking back from the newest scheduled run.
        # "unknown" (no readable result) is neither an update nor a failure: it doesn't count and doesn't
        # reset; a run of them is its own item below, so it stays visible without posing as a cause.
        n_bad = n_failed = 0
        failed_only, first, open_ended = True, None, True
        for v in reversed(seq):
            if v["result"] == "updated":
                open_ended = False
                break
            if v["result"] == "unknown":
                continue
            if v["result"] in ("failed", "stuck") and (v["created_at"][:10], v.get("cause")) in streak_skip:
                continue
            n_bad += 1
            first = v
            if failed_only and v["result"] in ("failed", "stuck"):
                n_failed += 1
            else:
                failed_only = False
        last_bad = next((v for v in reversed(seq) if v["result"] not in ("updated", "unknown")), None)
        n_unknown = 0
        for v in reversed(seq):
            if v["result"] != "unknown":
                break
            n_unknown += 1
        if n_unknown >= cfg["not_updated_needs_you"]:
            u = seq[-n_unknown]
            candidate(f"unknown:{key}", repo=key, name=name, kind="unknown", since=u["created_at"], count=n_unknown,
                      what=f"{name}: no readable result for {n_unknown} scheduled runs in a row ({seq[-1].get('reason', '')})",
                      evidence=seq[-1].get("html_url"),
                      check="whether the runs still upload their audit-summary artifact (the auditor can't tell if they updated)")
        # Reached the oldest run read without finding an update: the real start is earlier.
        at_least = "at least " if open_ended and n_bad else ""
        if n_failed >= cfg["failed_runs_needs_you"] and n_failed == n_bad:
            candidate(f"stale:{key}", repo=key, name=name, kind="failed", since=first["created_at"], count=n_bad,
                      since_prefix=at_least,
                      what=f"{name}: failed {at_least}{n_bad} scheduled runs in a row: {last_bad.get('reason', '')}",
                      evidence=last_bad.get("html_url"), check="the failed step in the newest run's log",
                      setting=_note(src, "failed_runs_needs_you", cfg))
        elif n_bad >= cfg["not_updated_needs_you"]:
            candidate(f"stale:{key}", repo=key, name=name, kind="not_updated", since=first["created_at"], count=n_bad,
                      since_prefix=at_least,
                      what=f"{name}: data not updated for {at_least}{n_bad} scheduled runs in a row: {last_bad.get('reason', '')}",
                      evidence=last_bad.get("html_url"),
                      check="the newest run's \"Scrape\" step log for the real error, then whether the site answers from a browser",
                      setting=_note(src, "not_updated_needs_you", cfg))
        r["_streak"] = (n_bad, at_least)

        # Stuck runs: one Ida line for everything waiting on a self-hosted runner.
        for v in stuck:
            if v.get("waiting_self_hosted") or (r["runner"] == "self-hosted" and not v["runner_name"]):
                ida_waiting.append((v["created_at"], name, v["html_url"]))
            else:
                candidate(f"stuck:{key}:{v['id']}", repo=key, name=name, kind="stuck", since=v["created_at"], count=1,
                          what=f"{name}: run {v['reason']}" + (f" ({cfg['missed_run_note']})" if cfg["missed_run_note"] else ""),
                          evidence=v["html_url"], check="whether the job has a runner; cancel and rerun if it's hung")

        # Schedule state and missed runs.
        if r["schedule"] == "manual":
            continue
        if r.get("workflow_state") == "disabled_inactivity":
            candidate(f"disabled:{key}", repo=key, name=name, kind="disabled", since=now_s, count=1,
                      what=f"{name}: GitHub switched the schedule off (60 days without repository activity)",
                      evidence=f"https://github.com/{key}/actions/workflows/openstates-scrape.yml",
                      check="\"Enable workflow\" on that page; then why nothing was committed for 60 days")
            continue
        if r.get("workflow_state") not in (None, "active"):
            report["schedule_off"].append(f"{name}: schedule {r['workflow_state'].replace('_', ' ')}")
            continue
        sched = [ts(run["created_at"]) for run in r["runs"] if run["event"] == "schedule"]
        # The fetch reads only a few days back; the runs judged before are in state.json.
        seen = sched + [ts(v["created_at"]) for v in verdicts.get(key, {}).values() if v["scheduled"]]
        if not seen:
            report["run_problems"].append(f"{name}: no scheduled run seen yet")
            continue
        last = max(seen)
        cron = (r.get("cron_live") or [r["schedule"]])[0]
        # A schedule longer than daily: the limits count from its next slot (CA 2025-26 runs monthly, #595/#596)
        allow = run_allowance(cron, last, cfg)
        missed[key] = {"name": name, "gap": hours(last, now), "late": hours(last, now) - allow, "last": last,
                       "cfg": cfg, "src": src, "cron": cron, "sched": sched,
                       "due": last + dt.timedelta(hours=24 + allow) if allow else None}

    # Missed runs: every expected repo late at once is one fleet line, not per-state items.
    # Only repos due a run by now count: a longer schedule whose slot hasn't come (CA monthly) can't be late.
    late = {k: m for k, m in missed.items() if m["late"] > m["cfg"]["missed_run_log_hours"]}
    due_now = {k: m for k, m in missed.items() if m["due"] is None or m["due"] <= now}
    if due_now and len(late) == len(due_now) and len(due_now) >= glob["fleet_min_states"]:
        not_due = len(missed) - len(due_now)
        report["fleet"].append(f"No scheduled scrape was created for any of the {len(due_now)} scheduled repos "
                               f"in over {glob['missed_run_log_hours']} h (GitHub, not the scrapers)."
                               + (f" {not_due} more with a longer schedule weren't due a run yet." if not_due else ""))
    else:
        for k, m in sorted(late.items(), key=lambda kv: kv[1]["name"]):
            cfg = m["cfg"]
            since_txt = f"{m['gap']:.0f} h"
            if m["due"]:  # a longer schedule: say when its run was due
                since_txt += f" (its schedule `{m['cron']}`: due {m['due']:%m-%d %H:%M} UTC)"
            note = f" ({cfg['missed_run_note']})" if cfg["missed_run_note"] else ""
            if m["late"] > cfg["missed_run_needs_you_hours"]:
                candidate(f"missed:{k}", repo=k, name=m["name"], kind="missed", since=iso(m["due"] or m["last"]), count=1,
                          what=f"{m['name']}: no scheduled run for {since_txt}{note}",
                          evidence=f"https://github.com/{k}/actions/workflows/openstates-scrape.yml",
                          check="the workflow page: is the schedule on, and did GitHub create the runs?",
                          setting=_note(m["src"], "missed_run_needs_you_hours", cfg))
            else:
                report["run_problems"].append(f"{m['name']}: no scheduled run for {since_txt}{note}")

    # A day GitHub dropped for everyone: one fleet line, reported once. A run can't name its day and
    # GitHub creates them up to a day late, so "the same day" means every expected repo has a dropped
    # slot within one 24-hour span (on 12-02/12-03 the matching put it on 12-02 for some, 12-03 for others).
    max_delay = glob["max_schedule_delay_hours"]
    with_runs = {k: m for k, m in missed.items() if m["sched"]}
    everyone_late = any(line.startswith("No scheduled scrape was created") for line in report["fleet"])
    if len(with_runs) >= glob["fleet_min_states"] and not everyone_late:
        dropped = {k: dropped_slots(m["cron"], m["sched"], now, max_delay) for k, m in with_runs.items()}
        reported = [ts(x) for x in fleet_dropped_reported]
        span = dt.timedelta(hours=24)
        for t0 in sorted({s for slots in dropped.values() for s in slots}):
            if any(abs(t0 - r) < span for r in reported):
                continue
            if all(any(t0 <= s < t0 + span for s in slots) for slots in dropped.values()):
                last = max(s for slots in dropped.values() for s in slots if t0 <= s < t0 + span)
                report["fleet"].append(
                    f"GitHub didn't create one day's scheduled runs for any of the {len(with_runs)} scheduled repos "
                    f"(cron times {t0:%m-%d %H:%M} to {last:%m-%d %H:%M} UTC): a day dropped for everyone, nothing to fix here.")
                fleet_dropped_reported.add(iso(t0))
                reported.append(t0)

    # Fleet failures: per shared cause, days in a row back from the newest (a day with no scheduled runs
    # at all is skipped).
    # Every cause with a fleet day in the last 2 days gets its line or item, not only the newest day's:
    # a confirmed cause's failures are kept out of the states' streaks, so a cause left out here would vanish
    # from both (review #464, third 1).
    recent = {}  # cause -> its newest fleet day
    for d, g in fleet_groups.items():
        if (now.date() - dt.date.fromisoformat(d)).days <= 2:
            for c in g:
                recent[c] = max(recent.get(c, d), d)
    for c, latest in sorted(recent.items(), key=lambda cd: (-dt.date.fromisoformat(cd[1]).toordinal(),
                                                             -len(fleet_groups[cd[1]][cd[0]]), cd[0])):
        names = fleet_groups[latest][c]
        n_days, first_day = 0, latest
        d = dt.date.fromisoformat(latest)
        for _ in range(KEEP_DAYS):
            ds = d.isoformat()
            if c in fleet_groups.get(ds, {}):
                n_days, first_day = n_days + 1, ds
            elif any_scheduled.get(ds):
                break
            d -= dt.timedelta(days=1)
        n_states = len({st for st, n in failed_by_day[latest][c]})
        label = _cause_label(c)
        if c == cause_mod.UNREAD:  # grouped by day alone, as before causes were read: not confirmed
            line = (f"{len(names)} repos in {n_states} states failed on {latest} ({', '.join(names)}); their "
                    f"logs weren't read, so a shared cause isn't confirmed; {n_days} day(s) in a row")
            what = (f"Fleet: {n_states} states failing on the same days, {n_days} days in a row "
                    f"({len(names)} repos on {latest}); their logs weren't read, so a shared cause isn't confirmed")
        elif not cause_mod.specific(c):  # the same way of failing, not the same error (review, second 3)
            line = (f"{len(names)} repos in {n_states} states failed on {latest} the same way, {label} "
                    f"({', '.join(names)}), but a shared cause isn't confirmed; {n_days} day(s) in a row")
            what = (f"Fleet: {n_states} states failing the same way, {n_days} days in a row "
                    f"({len(names)} repos on {latest}): {label}; a shared cause isn't confirmed")
        else:
            line = (f"{len(names)} repos in {n_states} states failed on {latest} with the same error, {label} "
                    f"({', '.join(names)}): one fleet problem; {n_days} day(s) in a row")
            what = (f"Fleet: {n_states} states failing with the same error, {n_days} days in a row "
                    f"({len(names)} repos on {latest}): {label}")
        if n_days >= glob["failed_runs_needs_you"]:
            candidate(fleet_key(c), repo=None, name="Fleet",
                      kind="fleet", since=f"{first_day}T00:00:00Z", count=n_days,
                      what=what, evidence=None, check=_fleet_check(c))
        else:
            report["fleet"].append(line)

    # The same HTTP status (403, 5xx) from several states' own sites on one day: it could be the sites or
    # it could be us (the runners' addresses, the proxy). Said, never assumed: each failure still counts in
    # its own state's streak.
    maybe_shared = set()  # repo names in a "same error, different sites" line
    if failed_by_day:
        newest = max(failed_by_day)
        if (now.date() - dt.date.fromisoformat(newest)).days <= 2:
            by_status = defaultdict(lambda: {"states": set(), "names": set(), "hosts": set()})
            for c, who in failed_by_day[newest].items():
                m = cause_mod.MAYBE_SHARED.match(c)
                if m and (newest, c) not in fleet_keys:
                    g = by_status[(m.group(1), m.group(2))]
                    g["states"] |= {st for st, _ in who}
                    g["names"] |= {n for _, n in who}
                    g["hosts"].add(m.group(3))
            for (cls, status), g in sorted(by_status.items()):
                if len(g["states"]) >= glob["fleet_min_states"] and len(g["hosts"]) > 1:
                    maybe_shared |= g["names"]
                    report["possibly_shared"].append(
                        f"{len(g['names'])} repos in {len(g['states'])} states got {cause_mod.code(cls)} {status} from "
                        f"{len(g['hosts'])} different sites on {newest} ({', '.join(sorted(g['names']))}): possibly "
                        f"one cause on our side (the runners' addresses or the proxy), not confirmed; each is "
                        f"counted as its own state's problem.")

    # Several states failing the same day outside any fleet group: said once, so a busy day doesn't read as
    # a coincidence of nothing; each failure has its own line below. "Each for its own reason" only when it's
    # shown (review #464, 9): every cause known and no two states sharing one; otherwise the line says what
    # isn't known or is shared below the fleet threshold.
    if failed_any:
        newest = max(failed_any)
        if (now.date() - dt.date.fromisoformat(newest)).days <= 2:
            grouped = {n for c, names in fleet_groups.get(newest, {}).items() for n in names}
            own = sorted((st, n) for st, n in failed_any[newest] if n not in grouped)
            if len({st for st, _ in own}) >= glob["fleet_min_states"]:
                names = ", ".join(n for _, n in own)
                unsure = []
                for c, who in sorted(failed_by_day.get(newest, {}).items()):
                    who = sorted((st, n) for st, n in who if n not in grouped)
                    if not who:
                        continue
                    if not cause_mod.specific(c):
                        unsure.append(f"{_cause_label(c)}: {', '.join(n for _, n in who)}")
                    elif len({st for st, _ in who}) > 1:
                        unsure.append(f"{', '.join(n for _, n in who)} share {_cause_label(c)} "
                                      f"({len({st for st, _ in who})} states, under the {glob['fleet_min_states']} "
                                      f"for a fleet problem)")
                if maybe_shared & {n for _, n in own}:
                    unsure.append("the same status from different sites, above")
                if not unsure:
                    report["separate_failures"].append(
                        f"{len(own)} repos failed on {newest} ({names}), each for its own reason: not a fleet "
                        f"problem; see each one below.")
                else:
                    report["separate_failures"].append(
                        f"{len(own)} repos failed on {newest} ({names}): not a fleet problem by the rule "
                        f"({glob['fleet_min_states']}+ states with the same cause), but not shown to be separate "
                        f"either: {'; '.join(unsure)}. See each one below.")

    # Ida starts the audit at a fixed time (Tamara, 12-10). The backup running it on IDA_CLOCK_DAYS audit days in a
    # row means Ida's start has stopped (an expired token, the timer, Ida off): the daily log alone would say so
    # quietly every day (review fixed-time, 2). Ida's next start clears it; a run by hand changes nothing; a run
    # without a fixed time (turned off) clears it too.
    backups = [list(b) for b in state.get("backup_days") or []]
    if started_by == "backup":
        if not backups or backups[-1][0] != audit_day:
            backups.append([audit_day, now_s])
    elif started_by != "hand":
        backups = []
    if len(backups) >= IDA_CLOCK_DAYS:
        candidate("ida:clock", repo=None, name="Ida", kind="ida_clock", since=backups[0][1], count=len(backups),
                  what=f"The audit wasn't posted at its fixed time for {len(backups)} days in a row (since "
                       f"{backups[0][0]}); GitHub's backup schedule posted it, hours late",
                  evidence=f"https://github.com/{audit_repo}/actions/workflows/state-auditor.yml" if audit_repo else None,
                  check="whether Ida started it: on Ida, `journalctl --user -u govbot-auditor-start` (HTTP 401: the "
                        "token expired; its date is in the auditor repo's README); if Ida did, why that run didn't "
                        "post (the daily log's \"Started by\" line links it)")

    if ida_waiting:
        ida_waiting.sort()
        names = ", ".join(sorted({n for _, n, _ in ida_waiting}))
        candidate("ida:offline", repo=None, name="Ida", kind="ida", since=ida_waiting[0][0], count=len(ida_waiting),
                  what=f"Ida offline? {names} waiting for a self-hosted runner since {ida_waiting[0][0][:16].replace('T', ' ')} UTC",
                  evidence=ida_waiting[0][2], check="whether Ida is on and her runners (ida-1…ida-4) are online")

    _patched(repos, items, cfgs, srcs, unreadable, audit_day, now_s, candidate, report)
    _vote_key_renames(repos, items, unreadable, candidate, report)
    _vote_key_returns(repos, items, unreadable, candidate, report)
    _format_failures(repos, items, unreadable, candidate, window_start, now, glob["fleet_min_states"])
    _no_bills(repos, items, unreadable, candidate)

    # Items: open, keep, clear, reopen as the same item.
    for k in list(items):
        # A patch's ready-for-upstream item is judged from its entry alone, even on such a day (_patched)
        if items[k].get("repo") in unreadable and not (k.startswith("patch:") and k.endswith(":upstream")):
            candidates.setdefault(k, {kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
    for k, c in sorted(candidates.items()):
        if k in items:
            items[k].update(c, since=min(items[k]["since"], c["since"]), last_seen=now_s)
            continue
        # Tamara, 12-10: Needs you is what needs fixing now. A problem that comes back as the same item (its repo
        # checked again, or back within same_item_within_runs after clearing) isn't new, but it needs fixing again,
        # so the Needs-you post lists it as "Back" (DC on 12-04, PA on 12-02 came back unannounced).
        back = closed.pop(k, None)
        if back is not None:  # its repo is checked again within 14 days: the same item, never new (review #467, 3)
            items[k] = dict(c, opened_at=back["opened_at"], last_seen=now_s, since=min(back["since"], c["since"]))
            # Unchecked while it was off the list: its start may be earlier than the runs read now.
            report["back_items"].append(dict(items[k], back_since=c["since"], back_since_prefix="at least "))
            continue
        old = cleared.pop(k, None)
        same = old is not None and _same_item(old, c, verdicts, cfgs, now)
        items[k] = dict(c, opened_at=old["opened_at"] if same else now_s, last_seen=now_s,
                        since=min(old["since"], c["since"]) if same else c["since"])
        if same:  # its own start this time, not the merged one (DC: back since 12-01, first since 10-23)
            report["back_items"].append(dict(items[k], back_since=c["since"],
                                             back_since_prefix=c.get("since_prefix", "")))
        else:
            report["new_items"].append(items[k])
    # No repo list (jurisdictions.yml unreadable): nothing was checked, so no item is cleared.
    for k in list(items):
        if k not in candidates and not jur_error:
            it = items.pop(k)
            if it.get("repo") and it["repo"] not in listed:  # left the auditor's list: not fixed, just not checked
                # Not "removed from jurisdictions.yml": a status change (manual → history) also drops a repo
                # from the list while it's still in the file (review #467, 4).
                closed[k] = dict(it, closed_at=now_s,
                                 closed_why="no longer checked (not in the auditor's list from jurisdictions.yml)")
                report["closed_items"].append(closed[k])
                continue
            repo_seq = sorted((v["created_at"] for v in verdicts.get(it.get("repo"), {}).values() if v["scheduled"]))
            cleared[k] = dict(it, cleared_at=now_s, cleared_after_run=repo_seq[-1] if repo_seq else now_s)
            report["cleared_today"].append(cleared[k])  # Tamara, 12-10: in the daily log, never in Needs you
    for k, it in sorted(cleared.items()):  # review #464, second 4: only the item moved from fleet:failing
        if it.get("migrated_from") == OLD_FLEET_KEY and it["cleared_at"] == now_s:
            report["fleet"].append(
                f"The fleet item open since {it['since'][:10]} is closed: it grouped failures by day before their "
                f"logs were read, so a shared cause was never confirmed; the failures since are shown with each "
                f"state.")
    for k in list(cleared):
        if hours(ts(cleared[k]["cleared_at"]), now) > 24 * 14:
            del cleared[k]
    for k in list(closed):
        if hours(ts(closed[k]["closed_at"]), now) > 24 * 14:
            del closed[k]
    report["open_items"] = [items[k] for k in sorted(items, key=lambda k: (items[k]["since"], k))]

    # The day's runs, per repo (only runs not reported before; first audit: the last 24 h).
    for r in sorted(repos, key=lambda r: r["name"]):
        key = r["scraper"]
        if key in unreadable:
            continue
        shown = [v for v in fresh_final.get(key, []) if not report["first_run"]
                 or ts(v["completed_at"] or v["created_at"]) >= now - dt.timedelta(hours=24)]
        lines = [_run_line(v, r, cfgs[key]) for v in sorted(shown, key=lambda v: v["created_at"])]
        for v in current.get(key, []):
            if v["result"] != "stuck":
                lines.append(f"{'scheduled' if v['scheduled'] else 'manual'} run {v['reason']}"
                             + (f" on {v['runner_name']}" if v["runner_name"] else ""))
        if lines:
            worst = "updated" if shown and not current.get(key) and all(v["result"] == "updated" for v in shown) else "other"
            report["runs"].append({"name": r["name"], "lines": lines, "kind": worst,
                                   "streak": r.get("_streak", (0, "")), "scraper": key,
                                   "updated": [v for v in shown if v["result"] == "updated"],
                                   "manual": sum(1 for v in shown if not v["scheduled"])})
        # proxy time
        ph = [v["proxy_hours"] for v in shown if v["proxy_hours"] is not None]
        if ph:
            report["proxy"].append((r["name"], len(ph), round(sum(ph), 2)))
        if any(v.get("proxy_unread") for v in shown):
            report["proxy_not_checked"].append(r["name"])
        # heads-up: the same bill skipped in each of the last N scheduled runs with a summary
        n = cfgs[key]["skipped_bill_heads_up"]
        with_sum = sorted((v for v in verdicts.get(key, {}).values() if v["scheduled"] and v.get("via") == "summary"),
                          key=lambda v: v["created_at"])[-n:]
        if len(with_sum) == n and all(v.get("skipped") for v in with_sum):
            common = set(with_sum[0]["skipped"]).intersection(*(set(v["skipped"]) for v in with_sum[1:]))
            if common:
                report["heads_up"].append(f"{r['name']}: skipped {n} scheduled runs in a row: "
                                          f"{', '.join(sorted(common))} (page errors)")

    # New bills: new_bills_seen per day (only days with new bills are written), told apart from
    # "format didn't run". Increments since the last report, so a late format run isn't lost.
    # Every day read is remembered; on the first audit only the last day is shown (older days would
    # otherwise come back as "new" the next day).
    cutoff = (now - dt.timedelta(days=3)).date().isoformat()
    show_from = (now - dt.timedelta(days=1)).date().isoformat() if report["first_run"] else cutoff
    for r in sorted(repos, key=lambda r: r["name"]):
        key = r["scraper"]
        if key in unreadable:
            continue
        # On demand and not run since the last log: nothing was expected of format.
        idle = r["schedule"] == "manual" and not any(ts(v["created_at"]) >= window_start for v in fresh_final.get(key, []))
        nbs = r.get("new_bills_seen")
        if nbs is None:
            unread = any(e.startswith("latest_timestamp_seen") for e in r.get("errors") or [])
            if not unread and format_night(r.get("format_runs"), window_start, now)[0] == "red":
                report["format_failed"].append(r["name"])  # never formatted, and its format is red (#722's hold too)
                continue
            if idle:
                continue
            if unread:
                report["bills_unreadable"].append(r["name"])
            else:
                report["bills_no_record"].append(r["name"])
            continue
        rep = reported_bills.setdefault(key, {})
        got = []
        for day in sorted(d for d in nbs if d >= cutoff):
            delta = int(nbs[day]) - int(rep.get(day, 0))
            if delta > 0 and day >= show_from:
                first_run = day == min(nbs) and not r["seeded"]
                got.append((day, delta, first_run))
            rep[day] = int(nbs[day])
        for day in [d for d in rep if d < (now - dt.timedelta(days=10)).date().isoformat()]:
            del rep[day]
        if got:
            for day, delta, first_run in got:
                report["new_bills"].append((r["name"], day, delta, first_run))
            continue
        if idle:
            continue
        fr = r.get("format_runs")
        if fr is None:
            report["bills_unreadable"].append(r["name"])
            continue
        # Since the last audit, so a run between two audits more than 24 h apart (Ida's start missed, the backup
        # the next morning) isn't lost; at least the last 24 h, so an audit rerun the same day can't report
        # "format didn't run" (review fixed-time, 1).
        format_from = min(window_start, now - dt.timedelta(hours=24))
        in_window = [f for f in fr if format_from <= ts(f["created_at"]) <= now]
        if any(f["conclusion"] == "success" for f in in_window):
            report["format_ran"].append(r["name"])
        elif any(f["status"] != "completed" for f in in_window):
            report["format_running"].append(r["name"])
        elif in_window:
            report["format_failed"].append(r["name"])
        else:
            report["format_not_run"].append(r["name"])

    # Weekly summary, Sundays: once for the audit day (a backup run on Monday morning is Sunday's audit; a second
    # run for the same Sunday doesn't post it again).
    # It covers the time since the last weekly (weekly_at), so an item cleared by the audit that posted one isn't
    # listed again in the next (review fixed-time, 4); without one, the last 7 days.
    if dt.date.fromisoformat(audit_day).weekday() == 6 and state.get("weekly_for") != audit_day:
        last_weekly = ts(state["weekly_at"]) if state.get("weekly_at") else None
        week_ago = last_weekly or now - dt.timedelta(days=7)
        this_week = (lambda t: t > last_weekly) if last_weekly else (lambda t: t >= week_ago)
        ongoing_days = glob["known_ongoing_days"]
        open_rows = [(it, (now - ts(it["since"])).days) for it in report["open_items"]]
        report["weekly"] = {
            "open": [(it, d) for it, d in open_rows if d <= ongoing_days],
            "ongoing": [(it, d) for it, d in open_rows if d > ongoing_days],
            "cleared": [c for c in cleared.values() if this_week(ts(c["cleared_at"]))],
            "closed": [c for c in closed.values() if this_week(ts(c["closed_at"]))],
        }

    # State to keep: verdicts slimmed after a week, dropped after KEEP_DAYS.
    keep_after = now - dt.timedelta(days=KEEP_DAYS)
    detail_after = now - dt.timedelta(days=DETAIL_DAYS)
    out_verdicts = {}
    for key, vs in sorted(verdicts.items()):
        kept = {}
        for rid, v in vs.items():
            t = ts(v["created_at"])
            if t < keep_after:
                continue
            kept[rid] = v if t >= detail_after else {**slim(v), **({"via": v["via"]} if "via" in v else {})}
        if kept or key in listed or jur_error:  # a removed repo's runs age out, then the repo goes
            out_verdicts[key] = dict(sorted(kept.items()))
    new_state = {"version": 1, "last_run": (prev_run or now_s) if jur_error else now_s, "verdicts": out_verdicts,
                 "items": dict(sorted(items.items())), "cleared": dict(sorted(cleared.items())),
                 "closed": dict(sorted(closed.items())),
                 # a repo no longer listed goes, as its verdicts do (review #467, 5; there before the PR)
                 "new_bills_reported": {k: dict(sorted(v.items())) for k, v in sorted(reported_bills.items())
                                        if k in listed or k in unreadable or jur_error},
                 "fleet_dropped_reported": sorted(d for d in fleet_dropped_reported
                                                  if ts(d) >= now - dt.timedelta(days=14))}
    if fixed_day:  # the day this audit posted for: Ida's start and the backup schedule skip a day already posted
        new_state["audit_day"] = fixed_day
    weekly_for, weekly_at = (audit_day, now_s) if report["weekly"] else (state.get("weekly_for"), state.get("weekly_at"))
    if weekly_for:
        new_state["weekly_for"] = weekly_for
    if weekly_at:
        new_state["weekly_at"] = weekly_at
    if backups:
        new_state["backup_days"] = backups
    # The list this run checked. Unreadable jurisdictions.yml: the last list, kept; with none saved yet, no
    # list at all, so the next run saves one instead of naming every repo as added (review #467, 2).
    kept_list = prev_listed if jur_error else listed
    if not jur_error and prev_listed:
        # A rename check that failed (502, timeout) is asked again at the next audit: for a repo with no item
        # the saved list is all that remembers its name (review #492, 1).
        kept_list = {**listed, **{k: n for k, n in prev_listed.items() if k in (facts.get("rename_errors") or {})}}
    if kept_list is not None:
        new_state["repos"] = dict(sorted(kept_list.items()))
    return new_state, report


ITEM_FIELDS = ("repo", "name", "kind", "since", "since_prefix", "count", "what", "evidence", "check", "setting")
# A fact not read today keeps the items that depend on it as they were (never cleared by a failed read).
PATCH_ITEM_FACTS = {"pr_closed": ("pr",), "back": ("pr", "latest"), "rebase": ("files", "upstream"),
                    "provenance": ("provenance",)}


def checked_state(p):
    """Whether a patch entry records its fix as checked (actions/pipeline-manager/README.md, "Checked"; Tamara 2027-01-01, replacing 3 clean days): it ran in
    the live pipeline (scheduled or started by hand) and the case it fixes occurred, the output matched a written
    expectation, and a second run changed nothing new. The auditor can't judge that, so it's judged by hand and recorded in the entry (`checked`,
    `checked_commit`, `checked_notes`). "yes" while checked_commit is the entry's fix_commit (either may be
    abbreviated); "stale" once fix_commit moved on (the fix changed, or a re-pin or rebase whose record wasn't moved);
    "no" with none recorded."""
    if not p.get("checked"):
        return "no"
    a, b = p["checked_commit"], p["fix_commit"]
    return "yes" if a.startswith(b) or b.startswith(a) else "stale"


def checked_notes(p):
    """checked_notes as shown: a URL as it is, a path with the repo it's in."""
    n = p["checked_notes"]
    return n if n.startswith("https://") else f"govbot-notes: {n}"


def _patched(repos, items, cfgs, srcs, unreadable, audit_day, now_s, candidate, report):
    """The weekly "Patched scrapers" section, and Needs you only when a stage is ready to move or something needs a
    decision (briefs/patched-scrapers.md; Tamara 12-30: also a PR closed without merging, a missing PROVENANCE.md, and
    a session left at back). Checked daily, so an item opens on the day it's ready."""
    for r in repos:
        key, name = r["scraper"], r["name"]
        if r.get("local_reason"):
            report["local"].append({"name": name, "reason": r["local_reason"]})
        p = r.get("patch")
        if not p:
            continue
        cfg, src = cfgs[key], srcs[key]
        f = r.get("patch_facts")
        days = (dt.date.fromisoformat(audit_day) - dt.date.fromisoformat(p["since"])).days
        # From the entry alone, so it's shown even when the run history wasn't read.
        row = {"name": name, "stage": p["stage"], "since": p["since"], "days": days, "patch": p, "facts": f,
               "checked": checked_state(p)}
        report["patched"].append(row)
        base = f"patch:{key}"

        def item(kind, **kw):
            candidate(f"{base}:{kind}", repo=key, name=name, kind=f"patch_{kind}", count=1, **kw)

        # From the entry alone, so judged even on a day the run history wasn't read (left out of the carry-over).
        stage = p["stage"]
        if stage == "running-patched" and row["checked"] == "yes":
            item("upstream", since=f"{p['checked']}T00:00:00Z",
                 what=f"{name}: ready for upstream: checked {p['checked']} on our fix {p['fix_commit'][:9]} "
                      f"(notes: {checked_notes(p)})",
                 evidence=(p["checked_notes"] if p["checked_notes"].startswith("https://") else
                           f"https://github.com/{p['fork_branch'].split(':')[0]}/commit/{p['fix_commit']}"),
                 # Tamara, 01-01: nothing goes to OpenStates until the fix is checked
                 # (actions/pipeline-manager/README.md, "Checked")
                 check="open our own issue (tamara-builds) with the test and running-patched results from the notes, "
                       "then the PR; then `stage: upstream` (and `since`) in jurisdictions.yml")
        if stage == "running-patched" and row["checked"] == "stale":  # why ready for upstream cleared, or never opened
            report["heads_up"].append(f"{name}: checked {p['checked']} on {p['checked_commit'][:9]}, but fix_commit is now "
                                      f"{p['fix_commit'][:9]}: not ready for upstream until it's checked again (or "
                                      "`checked_commit` moves, if the fix's code is the same)")
        if key in unreadable:  # its run history wasn't read: its other items stay as they are (the general rule)
            continue

        # A read that failed is named in the daily log too, not only in Sunday's section (review #629, 1).
        if f:
            report["unreadable"] += [f"{name}: patch {fact}: {e}" for fact, e in sorted((f.get("errors") or {}).items())]
        elif stage in patch_fetched():
            report["unreadable"].append(f"{name}: patch facts not read")
        # Facts expected but missing (a facts file from before this section) count as not read; a stage that isn't
        # fetched (test, back) has none to miss, so its fact items clear (e.g. "ready to go back" once at back).
        unread = set(f.get("errors") or {}) if f else (set(sum(PATCH_ITEM_FACTS.values(), ())) if stage in patch_fetched()
                                                       else set())
        for kind, needs in PATCH_ITEM_FACTS.items():
            k = f"{base}:{kind}"
            if k in items and unread & set(needs):
                candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})

        if stage == "back" and days > cfg["patch_back_days"]:
            item("back_stage", since=f"{p['since']}T00:00:00Z",
                 what=f"{name}: at stage back for {days} days (on OpenStates' image again since {p['since']})",
                 evidence=f"https://github.com/{key}/actions/workflows/openstates-scrape.yml",
                 check="the compared run on the default image; if it matches the current data, delete the patch entry "
                       "from jurisdictions.yml and the session's folder on Ida",
                 setting=_note(src, "patch_back_days", cfg))
        if not f:
            continue
        pr, latest = f.get("pr"), f.get("latest")
        if pr and pr["state"] == "closed" and not pr["merged"]:
            item("pr_closed", since=pr["closed_at"] or now_s,
                 what=f"{name}: our pull request {p['our_pr']} was closed without merging",
                 evidence=pr.get("html_url"),
                 check="the PR's last comments; then decide: rework it (a new PR, then update `our_pr`), or stay on our "
                       "image without a PR for now (remove `our_pr`, `stage: upstream`; our issue stays open)")
        if pr and pr["merged"] and latest and latest.get("contains_fix"):
            item("back", since=max(pr["merged_at"] or now_s, latest["built_at"] or now_s),
                 what=f"{name}: ready to go back: {p['our_pr']} merged {(pr['merged_at'] or '')[:10]} and in "
                      f"openstates/scrapers:latest (built {(latest['built_at'] or '')[:10]})",
                 evidence=pr.get("html_url"),
                 check="`stage: back` with the default image (and GitHub's runner where it can), one run compared with "
                       "the current data, then delete the entry")
        changed = sorted((n, c) for n, c in (f.get("upstream") or {}).items() if c.get("changed"))
        if changed:
            oldest = min(changed, key=lambda x: x[1]["date"])  # since: when the rebase was first needed
            newest = max(changed, key=lambda x: x[1]["date"])
            item("rebase", since=oldest[1]["date"],
                 what=f"{name}: rebase: upstream changed {', '.join(f'`{n}`' for n, _ in changed)} since our base "
                      f"{p['base_upstream'][:9]} (newest {newest[1]['date'][:10]})",
                 evidence=newest[1].get("html_url"),
                 check="rebase `fork_branch` on upstream main, rebuild and pin the image, compare one run again, then "
                       "update `fix_commit`, `base_upstream`, `docker_image` and `since`; if the fix's code changed, check it "
                       "again, otherwise move `checked_commit` to the new `fix_commit`")
        if f.get("provenance") is False:
            item("provenance", since=now_s,
                 what=f"{name}: {r['data']} has no PROVENANCE.md, which its README's notice links",
                 evidence=f"https://github.com/{r['data']}",
                 check="write it (sources, dates, known gaps), as govbot-data/ma-194th's")


def _plural(n, word):
    return f"{n:,} {word}" + ("" if n == 1 else "s")


def _vote_key_renames(repos, items, unreadable, candidate, report):
    """Needs you for a data repo with likely vote-key renames pending (format, #684): a pair in its RENAMES_FILE that
    no manifest in RELABELS_DIR lists. The scraper renamed a roll call's key, so format logged the same vote again
    under the new one and readers read it twice, until the one-time relabel of that repo, which runs on Tamara's OK.
    Two items, one at a time: `vote_keys:` while plain pairs are pending (the pairs a person decides named in its line),
    and `vote_keys_ambiguous:` while only pairs a person decides are left (ones a relabel declined, with their reasons,
    and ambiguous groups with a candidate not relabelled or kept: never a relabel OK), so plain pairs coming back
    after that post as new or Back. Open while any is left, so the same pairs the next night are the same item; it
    clears only when none is, and one back within same_item_within_runs runs is "Back" (the general rule). A read
    that failed, or the renames file gone while an item is open (it is never removed, so that isn't a relabel), keeps
    the item as it was; no renames file and no item open is nothing."""
    for r in repos:
        key, name = r["scraper"], r["name"]
        if key in unreadable:  # its run history wasn't read: its items are kept (the general rule)
            continue
        keys = (f"vote_keys:{key}", f"vote_keys_ambiguous:{key}")
        vk = r.get("vote_key_renames")
        failed = any(e.startswith(RENAMES_READ) for e in r.get("errors") or [])  # named in "Couldn't read"
        if failed or vk is None:
            kept = [k for k in keys if k in items]
            if not failed and kept:
                report["unreadable"].append(f"{name}: {RENAMES_READ}: {RENAMES_FILE} is gone from {r['data']}, though "
                                            f"it's never removed and an item is open: kept as it was")
            for k in kept:
                candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
            continue
        pending, person = vk.get("pending") or {}, vk.get("person") or {}
        if not pending and not person:
            continue
        n = sum(sum(by_rule.values()) for by_rule in pending.values())
        reasons = Counter()
        for by_reason in person.values():
            reasons.update(by_reason)
        p = sum(reasons.values())  # pairs, so pending + a person's + done add up to all pairs
        why = _reasons_text(reasons, sum((vk.get("groups") or {}).values()), vk.get("largest_group") or 0)
        rules = ", ".join(f"`{rule}`" for rule in sorted({rule for by_rule in pending.values() for rule in by_rule}))
        done = (f"; {vk['done']:,} of {vk['pairs']:,} relabelled" + (" or kept" if vk.get("kept") else "")
                if vk.get("done") else "")
        sources = ([f"each declined line in {RELABELS_DIR}/ (with its `reason`)"] if set(reasons) - {"ambiguous"} else [])
        sources += [f"each ambiguous group in {RENAMES_FILE} (its `new_keys` are the candidates)"] if "ambiguous" in reasons else []
        decide = (f"{' and '.join(sources)}: decide whether old and new key are one roll call; a later manifest lists "
                  f"each as relabelled or kept")
        since = min(list(pending) + list(person))
        if n:
            candidate(keys[0], repo=key, name=name, kind="vote_key_renames", since=since, count=n + p,
                      what=f"{name}: {_plural(n, 'likely vote-key rename')} (the same vote logged again under a new key, "
                           f"so readers read it twice){done}; a relabel OK is waiting"
                           + (f"; {p:,} more for a person to decide ({why})" if p else ""),
                      evidence=f"https://github.com/{r['data']}/blob/HEAD/{RENAMES_FILE}",
                      check=f"the pairs in that file ({rules}: old_key → new_key, one roll call) that no manifest in "
                            f"{RELABELS_DIR}/ lists; the one-time relabel of {r['data']} fixes them, on Tamara's OK"
                            + (f"; for the rest, {decide}" if p else ""))
        else:
            # Only pairs a person decides: never a relabel OK. The key is #687's vote_keys_ambiguous:, kept so an item
            # open before declines existed isn't posted as new.
            evidence = (f"https://github.com/{r['data']}/tree/HEAD/{RELABELS_DIR}" if vk.get("manifests") else
                        f"https://github.com/{r['data']}/blob/HEAD/{RENAMES_FILE}")
            candidate(keys[1], repo=key, name=name, kind="vote_key_person", since=since, count=p,
                      what=f"{name}: {_plural(p, 'likely vote-key rename')} for a person to decide ({why}){done}",
                      evidence=evidence, check=f"in {r['data']}, {decide}")


FIRST_LOAD_WAITING = "First load waiting"  # #722's ::error title: a new repo's first load held over 48 h, now red


def format_night(fr, window_start, now):
    """(tonight, red days in a row, whether that streak reaches the oldest day read, the oldest and newest red run of
    it) from a data repo's format runs (fetch reads 3 days). tonight is "green" (a run succeeded since the last audit,
    at least the last 24 h), "running", "red" (runs finished there, none succeeded) or None (no run, or no runs read),
    as the daily log's format line reads it. A day is green when a run that day succeeded."""
    if fr is None:
        return None, 0, False, None, None
    format_from = min(window_start, now - dt.timedelta(hours=24))
    in_window = [f for f in fr if format_from <= ts(f["created_at"]) <= now]
    if any(f["conclusion"] == "success" for f in in_window):
        tonight = "green"
    elif any(f["status"] != "completed" for f in in_window):
        tonight = "running"
    else:
        tonight = "red" if in_window else None
    days = defaultdict(list)
    for f in fr:
        if f["status"] == "completed":
            days[f["created_at"][:10]].append(f)
    streak, first, newest, green = 0, None, None, False
    for d in sorted(days, reverse=True):
        if any(f["conclusion"] == "success" for f in days[d]):
            green = True
            break
        streak += 1
        first = days[d][0]
        newest = newest or days[d][-1]
    # "at least": the streak reaches the first day fetch reads (3 days back), so it may have started before
    open_ended = bool(first) and not green and first["created_at"][:10] <= (now - dt.timedelta(days=3)).date().isoformat()
    return tonight, streak, open_ended, first, newest


NO_BILLS = "No bills"  # #722's ::error title, in extract-text.yml: format has run (a marker sha), yet no bills


def _no_bills(repos, items, unreadable, candidate):
    """Needs you when the newest finished extract run is red with #722's "No bills": format has run, but the repo has
    no bills. That usually means a wrong session id filed every bill under .windycivi/errors/wrong_session/, so it's
    an item whether the repo had bills before or never (a never-formatted repo with no bills is a green no-op in
    extract). One item per repo, `no_bills:`, with that run; it clears when the newest run isn't that red. Only that
    exact title; not part of the format fleet item. A read that failed keeps the item as it was."""
    for r in repos:
        key, name, data = r["scraper"], r["name"], r["data"]
        k = f"no_bills:{key}"
        if key in unreadable or any(e.startswith("extract run") for e in r.get("errors") or []):
            if k in items:
                candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
            continue
        run, err = r.get("extract_run") or {}, r.get("extract_error") or {}
        if run.get("conclusion") != "failure" or err.get("run") != run.get("id") or err.get("title") != NO_BILLS:
            continue
        candidate(k, repo=key, name=name, kind="no_bills", since=run["created_at"], count=1,
                  what=f"{name}: format has run but {data} has no bills",
                  evidence=run.get("html_url"),
                  check=f"check .windycivi/errors/ in {data} (wrong_session/ means a wrong session id: every bill was "
                        f"filed under it)")


FORMAT_FLEET = "fleet:format:"  # + the first night of the run: one item while format is red on fleet_min repos


def _format_failures(repos, items, unreadable, candidate, window_start, now, fleet_min):
    """Needs you when format is red (#722's review, S2): a data repo never formatted (no latest_timestamp_seen.txt)
    whose format run failed, at once, #722's first load held over 48 h included; a formatted one red on its second
    night in a row. Also for an on-demand pair, when a format run exists. One item per repo, `format:`, with the
    newest red run; it clears with the next green night. A night without a format run, one still running, or runs
    that couldn't be read keep it as it was.
    A night format is red on fleet_min repos or more at once is ONE fleet item (as the scrapers' fleet rule): the
    cause is GitHub or format itself, not the scrapers. #722's "First load waiting" isn't counted: it's the scrape,
    and each such repo gets its own item. The fleet's repos' own items aren't opened then (one already open stays as
    it is). A new fleet item's key and start are the first of the nights in a row with fleet_min red repos or more
    (UTC days, from the runs read: 3 days back), so an audit days late finds the same item as daily audits; while
    one is open and it's still a fleet night, its key and start stay. It clears on a night under fleet_min with a
    green run somewhere; with none green (nothing formatted anywhere), it's kept."""
    judged = []  # (repo, tonight, streak, open_ended, first, newest, the newest red run's annotation or None)
    for r in repos:
        key = r["scraper"]
        fr = r.get("format_runs")
        tonight, streak, open_ended, first, newest = format_night(fr, window_start, now)
        keep = key in unreadable or fr is None or tonight in (None, "running")
        err = r.get("format_error") if newest and (r.get("format_error") or {}).get("run") == newest.get("id") else None
        judged.append((r, "keep" if keep else tonight, streak, open_ended, first, newest, err))
    # #722's "First load waiting" is about the scrape, not format: never in the fleet count, always its own item with
    # the hand-start advice (Sartaj's review of #731, 1)
    red = [j for j in judged if j[1] == "red" and (j[6] or {}).get("title") != FIRST_LOAD_WAITING]
    fleet = len(red) >= fleet_min
    open_fleet = sorted(k for k in items if k.startswith(FORMAT_FLEET))
    if fleet:
        newest = max((j[5] for j in red), key=lambda f: f["created_at"])
        names = sorted(j[0]["name"] for j in red)
        shown = ", ".join(names[:3]) + (f" and {len(names) - 3} more" if len(names) > 3 else "")
        red_on = Counter()  # UTC day -> repos whose finished format runs that day all failed
        for r in repos:
            days = defaultdict(list)
            for f in r.get("format_runs") or []:
                if f["status"] == "completed":
                    days[f["created_at"][:10]].append(f["conclusion"] == "success")
            red_on.update(d for d, ok in days.items() if not any(ok))
        start = dt.date.fromisoformat(newest["created_at"][:10])
        while red_on[(start - dt.timedelta(days=1)).isoformat()] >= fleet_min:
            start -= dt.timedelta(days=1)
        # One already open and still a fleet night: its key and start stay (only 3 days of runs are read, so in a
        # longer outage the first red night found moves a day each day; Sartaj's review of #731, 2)
        k_fleet = open_fleet[0] if open_fleet else FORMAT_FLEET + start.isoformat()
        since = items[k_fleet]["since"] if open_fleet else f"{start.isoformat()}T00:00:00Z"
        candidate(k_fleet, repo=None, name="Fleet", kind="fleet_format", since=since, count=len(red),
                  what=f"Fleet: format failed on {len(red)} repos on the same night (GitHub or format itself, not the "
                       f"scrapers): {shown}",
                  evidence=newest.get("html_url"),
                  check="the newest run's failed step: the same error in each repo points at the format action or "
                        "GitHub; their own items aren't opened while it's one fleet night")
    elif open_fleet and not any(j[1] == "green" for j in judged):
        for k in open_fleet:
            candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
    in_fleet = {id(j[0]) for j in red} if fleet else set()
    for r, tonight, streak, open_ended, first, newest, err in judged:
        key, name, data = r["scraper"], r["name"], r["data"]
        k = f"format:{key}"
        if tonight in ("keep", "green") or id(r) in in_fleet:
            if (tonight == "keep" or id(r) in in_fleet) and k in items:  # open before the fleet night: kept
                candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
            continue
        never = r.get("new_bills_seen") is None and not any(
            e.startswith("latest_timestamp_seen") for e in r.get("errors") or [])
        if not never and streak < 2:
            continue  # one red night on a formatted repo: the daily log's line only
        waiting = bool(err) and err.get("title") == FIRST_LOAD_WAITING
        if waiting:
            why = ": its first load waited more than 48 h for a complete scrape, so nothing is loaded"
        elif err and err.get("message"):
            why = f" ({_code(err['message'], 80)})"  # from a log: capped and inert, as the rename checks' values
        else:
            why = ""
        at_least = "at least " if open_ended and streak > 1 else ""
        what = (f"{name}: the first format of {data} failed{why}" if never and streak < 2 else
                f"{name}: format of {data} failed {at_least}{streak} nights in a row{why}")
        check = ("the scraper repo's newest run: its scrape ended without its final commit, or is still going after "
                 "48 h; start a scrape by hand (#722: a first load waits for a complete scrape)" if waiting else
                 "the failed step in that run's log; format runs again every night")
        candidate(k, repo=key, name=name, kind="first_format_failed" if never else "format_failed",
                  since=first["created_at"], count=streak, since_prefix=at_least,
                  what=what, evidence=newest.get("html_url"), check=check)


# A return's vote (format: against the new key's newest line) in plain words, in this order
RETURN_WORDS = {"identical": "the same vote", "differs": "different", "no_line": "nothing under the new key to compare"}


def _vote_key_returns(repos, items, unreadable, candidate, report):
    """Needs you for a data repo where an old vote key came back after the relabel (RETURNS_FILE) and no manifest line
    settles it yet (fetch.open_returns): the scraper logged a roll call under its old key again, so a person decides
    whether it's the relabelled vote again or a roll call of its own. One item per repo, `vote_key_returns:`, open
    while any return is; it clears when every one is settled, and one back within same_item_within_runs runs is "Back"
    (the general rule). It counts keys, not nights (fetch.open_returns), and, as every item, keeps its first start
    while it's open. A read that failed, or the file gone while the item is open (it is never removed), keeps the item
    as it was; no file and no item open is nothing."""
    for r in repos:
        key, name = r["scraper"], r["name"]
        if key in unreadable:
            continue
        k = f"vote_key_returns:{key}"
        vr = r.get("vote_key_returns")
        failed = any(e.startswith(RETURNS_READ) for e in r.get("errors") or [])  # named in "Couldn't read"
        if failed or vr is None:
            if k in items:
                if not failed:
                    report["unreadable"].append(f"{name}: {RETURNS_READ}: {RETURNS_FILE} is gone from {r['data']}, "
                                                f"though it's never removed and an item is open: kept as it was")
                candidate(k, **{kk: items[k][kk] for kk in ITEM_FIELDS if kk in items[k]})
            continue
        by_vote = vr.get("open") or {}
        n = sum(by_vote.values())
        if not n:
            continue
        kinds = [f"{by_vote[v]:,} {words}" for v, words in RETURN_WORDS.items() if by_vote.get(v)]  # fetch's votes only
        shown = vr.get("examples") or []

        def example(x):
            when = x["night"] if x.get("nights", 1) == 1 else f"last {x['night']}, {x['nights']} nights"
            if x.get("after_settle"):
                when += f", again after the settle in {_code(x['after_settle'], 80)}"
            return (f"{_code(x['bill'], 80)}: {_code(x['old_key'], 80)} → {_code(x['new_key'], 80)} "
                    f"({RETURN_WORDS[x['vote']]}, {when})")
        more = f" and {n - len(shown):,} more" if n > len(shown) else ""
        candidate(k, repo=key, name=name, kind="vote_key_returns", since=vr.get("since"), count=n,
                  what=f"{name}: {_plural(n, 'old vote key')} came back after the relabel, for a person to decide "
                       f"({', '.join(kinds)})",
                  evidence=f"https://github.com/{r['data']}/blob/HEAD/{RETURNS_FILE}",
                  check=f"in {r['data']}, each key in {RETURNS_FILE} (old_key → new_key, the night it came back) "
                        f"that no manifest in {RELABELS_DIR}/ settles, e.g. {'; '.join(map(example, shown))}{more}: "
                        f"decide whether it's the relabelled roll call logged again or a roll call of its own; a "
                        f"manifest line for the same keys with `settles_return`, relabelled or kept, and that night "
                        f"or later settles it (one after a settle also needs `settles_after`: that manifest's name)"
                        + (". A \"different\" can also be the same vote as an earlier version of the new key's roll "
                           "call (it was corrected later): before keeping one, compare it with the new key's earlier "
                           "lines in the bill's vote log, as keeping the same vote records it twice"
                           if by_vote.get("differs") else ""))

# #688's decline codes (its REASONS, at 70ab3d4) in plain words, each to follow "where". A code not here is shown as
# written, in a code span.
DECLINE_WORDS = {
    "old_key_two_ids": "the old key named two roll calls",
    "old_key_returned": "the old key came back after the rename",
    "twins": "another pair has the same old or new key",
    "chain": "the key was renamed again",
    "key_missing": "a key is missing from the log",
    "n_has_earlier_lines": "the new key has lines from before the night it was noted",
    "new_key_night_differs": "the new key first shows up after the night it was noted",
    "old_ids_differ": "the old key's id isn't the one noted",
    "old_id_third_key": "the old id also holds a third key",
    "old_key_still_scraped": "the old key is still in the current scrape",
    "new_key_not_scraped": "the new key isn't in the current scrape",
    "readers_count": "the bill's vote count wouldn't drop by exactly one per pair",
    "no_such_bill": "the bill isn't in the repo",
    "no_round_trip": "a line to change wouldn't be rewritten exactly as it reads",
    "extra_rule": "the rule is listed but not applied yet",
}
MAX_REASONS = 5  # reasons shown in a line; the rest are counted


def _reasons_text(reasons, groups, largest):
    """"5 where the old key named two roll calls; 2 in 1 ambiguous group, where two new keys could be the one old
    vote": the pairs for a person, by reason, the most first; after MAX_REASONS, "and N other reasons"."""
    parts = []
    ranked = sorted(reasons.items(), key=lambda wm: (-wm[1], wm[0]))
    for code, m in ranked[:MAX_REASONS]:
        if code == "ambiguous":
            where = f"in {_plural(groups, 'ambiguous group')}, " if groups else ""
            parts.append(f"{m:,} {where}where {'two' if groups and largest <= 2 else 'two or more'} new keys could be "
                         f"the one old vote")
        elif code in DECLINE_WORDS:
            parts.append(f"{m:,} where {DECLINE_WORDS[code]}")
        else:
            parts.append(f"{m:,} with reason `{code}`")
    if len(ranked) > MAX_REASONS:
        parts.append(f"and {_plural(len(ranked) - MAX_REASONS, 'other reason')}")
    return "; ".join(parts)


def _note(sources, name, cfg):
    src = sources.get(name)
    return f"{name} = {cfg[name]} ({src})" if src else None


def _same_item(old, new, verdicts, cfgs, now):
    """A problem that clears and comes back within `same_item_within_runs` runs is the same item."""
    repo = old.get("repo")
    if not repo:
        return hours(ts(old["cleared_at"]), now) <= 48
    n = cfgs.get(repo, {}).get("same_item_within_runs", 2)
    between = [v for v in verdicts.get(repo, {}).values()
               if v["scheduled"] and old["cleared_after_run"] < v["created_at"] < new["since"]]
    return len(between) <= n


def _bills_text(v):
    b0, b1 = v["bills_before"], v["bills_after"]
    if b0 is None or b1 is None:
        return "updated, bill count not recorded"
    if b1 > b0:
        return f"updated, +{b1 - b0:,} bills ({b0:,} → {b1:,})"
    if b1 < b0:
        return f"updated, but bills went down: {b0:,} → {b1:,}"
    return f"re-scraped, no new bills ({b1:,}, same as before)"


def fleet_key(c):
    """A fleet item's key follows its cause, not its rank: two causes never swap keys (or start dates)."""
    return "fleet:" + hashlib.sha1(c.encode()).hexdigest()[:10]


def _cause_label(c):
    if c == cause_mod.UNREAD:
        return "cause unknown (their logs weren't read)"
    if c.startswith("no exception; failed in step "):
        return f"a failure in step \"{c[len('no exception; failed in step '):]}\", with no exception in the logs"
    if c == "stuck":
        return "runs stuck queued or running"
    if c == cause_mod.NO_FAILED_JOB:
        return "runs that failed with no failed job (no log to read)"
    if c == cause_mod.NO_FAILED_STEP:
        return "failed jobs with no failed step (their logs not searched)"
    if c in ("cancelled", "timed out"):
        return f"runs {c}"
    if c.startswith("failure type "):
        return f"{cause_mod.code(c[len('failure type '):])} in their summaries' failure type"
    return cause_mod.code(c)


def _fleet_check(c):
    if c == "stuck":
        return "the runners: Ida's, or GitHub's queue"
    if c == cause_mod.NO_FAILED_STEP:
        return "the runners: whether they lost contact mid-job (Ida's), then the jobs' logs by hand"
    if c in ("cancelled", "timed out", cause_mod.NO_FAILED_JOB):
        return "what stopped them: timeout-minutes, a newer run of the same workflow, or a person"
    if not cause_mod.specific(c):
        return ("the failed step in the newest runs' logs, then a change merged to govbot main just before the "
                "first failed day (the Oct–Nov 2026 outage was Python 3.9 removed from the runners)")
    return f"what these runs share that gives {cause_mod.code(c)}: a change merged to govbot main, a dependency, or the runners"


def _run_line(v, repo, cfg):
    kind = "" if v["scheduled"] else "manual: "
    where = f" on {v['runner_name']}" if v["runner_name"] and v["runner_name"].startswith("ida") else ""
    if v["result"] == "updated":
        if v["via"] == "warning_history":
            text = "updated (from warning_history; no bill numbers)"
        else:
            text = _bills_text(v)
        if v["skipped"]:
            text += f"; {len(v['skipped'])} bills skipped (page errors): {', '.join(v['skipped'])}"
            if v["skips_truncated"]:
                text += " and possibly more (only the first 5 error lines are kept)"
        if v["counts_recorded"] is False:
            text += "; counts not recorded"
    elif v["result"] == "not_updated":
        text = f"not updated: {v['reason']}"
    elif v["result"] == "failed":
        text = f"failed: {v['reason']}"
    else:
        text = v["reason"]
    return f"{kind}{text}{where} ([run]({v['html_url']}))"
