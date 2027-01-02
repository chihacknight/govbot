#!/usr/bin/env python3
"""Offline tests for the state auditor. Run: cd actions/state-auditor && python3 test_state_auditor.py

Real data: fixtures/history.json (every run of the running scraper repos 2026-09-25 →
12-05, their summaries and warning histories, fetched read-only). Replayed day by day at 20:00 UTC:
- October: VI, GU and PA reach "needs you" by their third stale scheduled run;
- the Oct–Nov outage (all 9 running repos red, Python 3.9; logs unread, so not a confirmed cause): one fleet
  item, and each state reaching 3 bad runs opens its own item too (Tamara, 12-10);
- 11-29 → 12-05: GitHub dropped one day's scheduled runs for every repo: one fleet line, no items.
Hand-made facts cover what those days don't: stuck runs, Ida offline, missed runs, a schedule
switched off, skipped bills, settings mistakes, new bills.
"""
import copy
import datetime as dt
import json
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import yaml  # noqa: E402

import render  # noqa: E402
import settings as settings_mod  # noqa: E402
from judge import iso, judge, ts  # noqa: E402
from replay import facts_at, replay  # noqa: E402

HISTORY = json.loads((HERE / "fixtures/history.json").read_text())
SETTINGS = yaml.safe_load((HERE / "audit-settings.example.yml").read_text())
EVIDENCE_STARTS = "2026-10-02T00:00:00Z"  # warning_history entries begin 10-02
D = dt.date.fromisoformat


def at(s):
    return ts(s if s.endswith("Z") else s + "Z")


_october = None


def october_to_december():
    """One replay 10-02 → 12-05, shared by the tests that read it."""
    global _october
    if _october is None:
        _october = replay(HISTORY, SETTINGS, D("2026-10-02"), D("2026-12-05"), since=EVIDENCE_STARTS)
    return _october


def opened(days, prefix=""):
    return [(t.date().isoformat(), it["what"]) for t, _, rep in days for it in rep["new_items"]
            if it["what"].startswith(prefix)]


class RealDays(unittest.TestCase):
    def test_october_vi_gu_pa_by_third_stale_run(self):
        days = [d for d in october_to_december() if d[0].date() <= D("2026-10-29")]
        for name in ("VI", "GU", "PA"):
            first = next(((t, it) for t, _, rep in days for it in rep["new_items"]
                          if it.get("name") == name and it["kind"] in ("not_updated", "failed")), None)
            self.assertIsNotNone(first, f"{name} never reached needs you")
            t, it = first
            # opened at the first 20:00 audit after its third stale scheduled run had finished
            self.assertGreaterEqual(it["count"], 3, name)
            prev = [rep for tt, _, rep in days if tt == t - dt.timedelta(days=1)]
            if prev:
                row = next((r for r in prev[0]["runs"] if r["name"] == name), None)
                self.assertTrue(row is None or row["streak"][0] < 3, f"{name} should have opened a day earlier")

    def test_october_lists_every_other_item(self):
        """Everything else October raises, for Tamara to check against silent-failures-audit.md."""
        items = opened([d for d in october_to_december() if d[0].date() <= D("2026-10-29")])
        names = sorted({w.split(":")[0] for _, w in items})
        self.assertEqual(names, ["DC", "GU", "MI", "MP", "NJ", "OH", "PA", "USA", "VI"])
        unknown = sorted({w.split(":")[0] for _, w in items if "no readable result" in w})
        # warning_history has entries for only a few October days in these repos; their summaries expired
        self.assertEqual(unknown, ["DC", "MI", "MP", "NJ", "OH", "USA"])

    def test_outage_is_one_fleet_item_and_each_states_own(self):
        """The 10-30 to 11-01 outage (9 states, logs unread): one fleet item, which says a shared cause isn't
        confirmed. Tamara, 12-10 (the strict rule): an unconfirmed grouping keeps no failure out of a state's
        streak, so each state that reaches 3 bad runs needs you too, on the day it does."""
        days = [d for d in october_to_december() if D("2026-10-30") <= d[0].date() <= D("2026-11-26")]
        items = opened(days)
        self.assertEqual([w for _, w in items if w.startswith("Fleet") and "format failed" not in w],
                         ["Fleet: 9 states failing on the same days, 3 days in a row (9 repos on 2026-11-01); "
                          "their logs weren't read, so a shared cause isn't confirmed"])
        self.assertEqual([(d, w.split(":")[0]) for d, w in items if not w.startswith("Fleet") and " format of " not in w],
                         [("2026-10-30", "MI"), ("2026-10-31", "DC"), ("2026-10-31", "NJ"),
                          ("2026-11-01", "MP"), ("2026-11-01", "OH"), ("2026-11-01", "USA")])
        self.assertTrue(all("its log wasn't read" in w for _, w in items if not w.startswith("Fleet")
                            and " format of " not in w))
        lines = [line for _, _, rep in days[:2] for line in rep["fleet"]]
        self.assertEqual(len(lines), 2)  # day 1 and 2: a fleet line in the daily log, not a fleet item yet

    def test_fleet_item_clears_after_the_outage(self):
        days = october_to_december()
        state = next(s for t, s, _ in days if t.date() == D("2026-11-30"))
        self.assertEqual([k for k in state["items"] if k.startswith("fleet:")], [])

    def test_dropped_day_is_one_fleet_line(self):
        days = [d for d in october_to_december() if d[0].date() >= D("2026-11-29")]
        lines = [(t.date(), line) for t, _, rep in days for line in rep["fleet"] if "dropped for everyone" in line]
        self.assertEqual(len(lines), 1, lines)
        self.assertEqual([w for _, w in opened(days) if "no scheduled run" in w], [])

    def test_dc_three_fallbacks_in_december(self):
        """DC fell back to its old data on 12-01, 12-03 and 12-04 (green runs), then updated 12-05. Under the
        strict rule (Tamara, 12-10) DC's item opened in the outage (10-31) and cleared with its 11-28 update; the
        December fallbacks bring it back on 12-04 as the same item (back within 2 runs), not a new one."""
        days = october_to_december()
        dec4 = next(s for t, s, _ in days if t.date() == D("2026-12-04"))
        it = dec4["items"]["stale:govbot-openstates-scrapers/dc-legislation"]
        self.assertEqual(it["what"], "DC: data not updated for 3 scheduled runs in a row: error not recorded; kept the last data")
        self.assertEqual(it["opened_at"][:10], "2026-10-31")
        nov28 = next(s for t, s, _ in days if t.date() == D("2026-11-28"))
        self.assertNotIn("stale:govbot-openstates-scrapers/dc-legislation", nov28["items"])
        self.assertNotIn("stale:govbot-openstates-scrapers/dc-legislation", days[-1][1]["items"])


class Determinism(unittest.TestCase):
    def test_same_inputs_same_output(self):
        t = at("2026-12-05T20:00:00")
        state = next(s for tt, s, _ in october_to_december() if tt.date() == D("2026-12-02"))
        a = judge(facts_at(HISTORY, t, EVIDENCE_STARTS), SETTINGS, copy.deepcopy(state), t)
        b = judge(facts_at(HISTORY, t, EVIDENCE_STARTS), SETTINGS, copy.deepcopy(state), t)
        self.assertEqual(json.dumps(a, sort_keys=True, default=str), json.dumps(b, sort_keys=True, default=str))
        self.assertEqual(render.daily_log(a[1]), render.daily_log(b[1]))

    def test_three_days_late_equals_three_daily_runs(self):
        days = october_to_december()
        start = next(s for t, s, _ in days if t.date() == D("2026-11-30"))
        daily = next(s for t, s, _ in days if t.date() == D("2026-12-03"))
        t = at("2026-12-03T20:00:00")
        late, _ = judge(facts_at(HISTORY, t, EVIDENCE_STARTS), SETTINGS, copy.deepcopy(start), t)
        self.assertEqual({k: (v["since"], v["count"]) for k, v in late["items"].items()},
                         {k: (v["since"], v["count"]) for k, v in daily["items"].items()})
        self.assertEqual({k: sorted(v) for k, v in late["verdicts"].items()},
                         {k: sorted(v) for k, v in daily["verdicts"].items()})


# ------------------------------------------------------------------ hand-made facts

NOW = at("2026-12-10T20:00:00")


def run(i, created, event="schedule", status="completed", conclusion="success", summary=None, hours_long=1.0,
        runner="GitHub Actions 1", waiting=False):
    c = at(created)
    done = c + dt.timedelta(hours=hours_long)
    return {"id": i, "event": event, "status": status, "conclusion": conclusion if status == "completed" else None,
            "created_at": iso(c), "html_url": f"https://example/run/{i}", "started_at": iso(c),
            "completed_at": iso(done) if status == "completed" else None, "runner_name": runner,
            "waiting_self_hosted": waiting, "summary": summary, "summary_error": None if summary else "no audit-summary artifact",
            "known": False}


def fresh(before=100, after=100, **kw):
    s = {"source": "🕷️ Fresh scrape", "status": "✅ Success", "failure_type": "NONE", "bills": after,
         "error_count": 0, "errors": [], "skipped_count": 0, "skipped_items": [],
         "distinct_bills_before": before, "distinct_bills_after": after}
    s.update(kw)
    return s


def fallback(ft="UNKNOWN"):
    return {"source": "📦 Nightly fallback", "status": "✅ Success", "failure_type": ft, "bills": 0,
            "error_count": 3, "errors": ["Traceback (most recent call last):"], "skipped_count": 0,
            "skipped_items": [], "distinct_bills_before": 100, "distinct_bills_after": 100}


def repo(name, runs, runner="github", schedule="0 4 * * *", state=None, session=None, **kw):
    st = state or name.split()[0].lower()
    r = {"name": name, "state": st, "session": session, "kind": "pair" if session else "old",
         "scraper": f"org/{name.lower().replace(' ', '-')}-scraper", "data": f"data/{name.lower().replace(' ', '-')}",
         "schedule": schedule, "runner": runner, "seeded": False, "cron_live": [schedule] if schedule != "manual" else [],
         "workflow_state": "active", "runs": runs, "warning_history": None, "new_bills_seen": {},
         "format_runs": [], "errors": []}
    r.update(kw)
    return r


def daily(i0, days, summary_fn, end="2026-12-10T05:00:00"):
    e = at(end)
    return [run(i0 + k, iso(e - dt.timedelta(days=days - 1 - k))[:-1], summary=summary_fn(k)) for k in range(days)]


def audit(repos, now=NOW, settings_doc=SETTINGS, state=None):
    return judge({"now": iso(now), "jurisdictions_error": None, "repos": repos}, settings_doc, state, now)


class HandMade(unittest.TestCase):
    def healthy(self, n):
        return [repo(f"H{k}", daily(1000 * (k + 1), 4, lambda _: fresh())) for k in range(n)]

    def test_skipped_bills_line_and_heads_up(self):
        pa_errors = [f"12:32:55 ERROR openstates: Bill {b} did not scrape due to the page scraping error. Skip"
                     for b in ("SB 64", "SB 806", "HB 193", "HB 2408")]
        s = lambda k: fresh(5276, 5284, error_count=4, errors=pa_errors)  # noqa: E731
        _, rep = audit([repo("PA", daily(1, 3, s))] + self.healthy(2))
        text = render.daily_log(rep)
        self.assertIn("PA: updated, 4 bills skipped (page errors): SB 64, SB 806, HB 193, HB 2408", text)
        self.assertIn("PA: skipped 3 scheduled runs in a row: HB 193, HB 2408, SB 64, SB 806 (page errors)", text)
        self.assertNotIn("deletions", text)
        self.assertEqual(rep["new_items"], [])  # a heads-up, not "needs you"

    def test_skips_beyond_five_lines_are_flagged(self):
        errs = [f"ERROR openstates: Bill HB {n} did not scrape due to the page scraping error. Skip" for n in range(5)]
        _, rep = audit([repo("PA", daily(1, 1, lambda k: fresh(errors=errs, error_count=9)))])
        self.assertIn("possibly more (only the first 5 error lines are kept)", render.daily_log(rep))

    def test_counts_not_recorded_is_never_zero(self):
        s = lambda k: fresh(2688, 2688, bills=None, duration="N/A")  # noqa: E731
        _, rep = audit([repo("OH", daily(1, 1, s))])
        text = render.daily_log(rep)
        self.assertIn("OH: counts not recorded", text)
        self.assertIn("OH no new bills", text)
        self.assertNotIn("likely", text)  # never the summary's guesses

    def test_three_fallbacks_need_you_manual_runs_dont_count(self):
        runs = daily(1, 3, lambda k: fallback("H4_SERVER_DOWN"))
        runs.append(run(99, "2026-12-10T08:00:00", event="workflow_dispatch", summary=fresh(100, 101)))
        _, rep = audit([repo("PA", runs)])
        self.assertEqual([it["what"] for it in rep["new_items"]],
                         ["PA: data not updated for at least 3 scheduled runs in a row: the site was down (server errors); kept the last data"])

    def test_failed_runs_and_unknown(self):
        failed = daily(1, 3, lambda k: None)
        for r in failed:
            r["conclusion"] = "failure"
        _, rep = audit([repo("CT 2025", failed, session="2025", state="ct")])
        self.assertEqual(rep["new_items"][0]["kind"], "failed")
        self.assertIn("failed before recording a result", rep["new_items"][0]["what"])
        _, rep = audit([repo("XX", daily(10, 3, lambda k: None))])
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["unknown"])

    def test_stuck_run_and_ida_offline(self):
        ida = repo("MA 194th", [run(1, "2026-12-09T10:00:00", event="workflow_dispatch", status="queued", runner=None,
                                    waiting=True)], runner="self-hosted", schedule="manual", session="194th", state="ma")
        fl = repo("FL 2027", [run(2, "2026-12-09T12:00:00", event="workflow_dispatch", status="queued", runner=None,
                                  waiting=True)], runner="self-hosted", schedule="manual", session="2027", state="fl")
        gh = repo("NJ", [run(3, "2026-12-09T05:00:00", status="in_progress")])
        _, rep = audit([ida, fl, gh])
        whats = sorted(it["what"] for it in rep["new_items"])
        self.assertEqual(len(whats), 2)
        self.assertTrue(whats[0].startswith("Ida offline? FL 2027, MA 194th waiting for a self-hosted runner since 2026-12-09 10:00"))
        self.assertTrue(whats[1].startswith("NJ: run in progress for 39 h"))

    def test_missed_runs_30_and_54_hours(self):
        late40 = repo("AA", daily(1, 3, lambda k: fresh(), end="2026-12-09T04:00:00"))
        late60 = repo("BB", daily(10, 3, lambda k: fresh(), end="2026-12-08T08:00:00"))
        _, rep = audit([late40, late60] + self.healthy(3))
        self.assertIn("AA: no scheduled run for 40 h", rep["run_problems"])
        self.assertEqual([it["what"] for it in rep["new_items"]], ["BB: no scheduled run for 60 h"])

    def test_every_repo_late_is_one_fleet_line(self):
        repos = [repo(f"R{k}", daily(100 * k, 3, lambda _: fresh(), end="2026-12-08T04:00:00")) for k in range(4)]
        _, rep = audit(repos)
        self.assertEqual(rep["new_items"], [])
        self.assertEqual(len(rep["fleet"]), 1)
        self.assertIn("No scheduled scrape was created for any of the 4", rep["fleet"][0])

    def test_schedule_switched_off_by_github(self):
        _, rep = audit([repo("GU", daily(1, 2, lambda k: fresh()), workflow_state="disabled_inactivity")])
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["disabled"])
        self.assertIn("60 days without repository activity", rep["new_items"][0]["what"])

    def test_same_item_when_it_comes_back_within_two_runs(self):
        bad = lambda k: fallback()  # noqa: E731
        runs = daily(1, 3, bad, end="2026-12-07T05:00:00")
        s1, rep1 = audit([repo("VI", runs)], now=at("2026-12-07T20:00:00"))
        self.assertEqual(len(rep1["new_items"]), 1)
        runs2 = runs + [run(10, "2026-12-08T05:00:00", summary=fresh())]
        s2, rep2 = audit([repo("VI", runs2)], now=at("2026-12-08T20:00:00"), state=s1)
        self.assertEqual(s2["items"], {})
        runs3 = runs2 + daily(20, 3, bad, end="2026-12-11T05:00:00")
        s3, rep3 = audit([repo("VI", runs3)], now=at("2026-12-11T20:00:00"), state=s2)
        self.assertEqual(rep3["new_items"], [])  # the same item, not announced again
        self.assertEqual(list(s3["items"].values())[0]["since"], runs[0]["created_at"])

    def test_new_bills_never_zero_without_knowing(self):
        a = repo("VA 2027", daily(1, 1, lambda k: fresh(489, 490)), session="2027", state="va",
                 new_bills_seen={"2026-12-10": 1}, format_runs=[{"created_at": "2026-12-10T06:00:00Z", "status": "completed", "conclusion": "success"}])
        b = repo("NC 2025", daily(10, 1, lambda k: fresh()), session="2025", state="nc",
                 format_runs=[{"created_at": "2026-12-10T06:00:00Z", "status": "completed", "conclusion": "success"}])
        c = repo("OK 2027", daily(20, 1, lambda k: fresh()), session="2027", state="ok", format_runs=[])
        d = repo("TX 90R", daily(30, 1, lambda k: fresh(0, 1855)), session="90R", state="tx", new_bills_seen={"2026-12-10": 1855})
        e = repo("CT 2025", daily(40, 1, lambda k: fresh()), session="2025", state="ct", new_bills_seen=None)
        _, rep = audit([a, b, c, d, e])
        text = render.daily_log(rep)
        self.assertIn("VA 2027 +1", text)
        self.assertIn("TX 90R +1,855 (first run: every bill counts as new)", text)
        self.assertIn("no new bills (format ran): NC 2025", text)
        self.assertIn("format didn't run: OK 2027", text)
        self.assertIn("no new-bill record yet (format hasn't written one): CT 2025", text)
        self.assertNotRegex(text, r"\+0\b")

    def test_proxy_time_not_cost(self):
        r = repo("AR 2027", daily(1, 1, lambda k: fresh(), ), runner="proxy", session="2027", state="ar")
        r["runs"][0]["completed_at"] = iso(at(r["runs"][0]["started_at"]) + dt.timedelta(minutes=90))
        ida = repo("TX 89R", [run(5, "2026-12-10T03:00:00", event="workflow_dispatch", summary=fresh(), runner="ida-3")],
                   runner="proxy", session="89R", state="tx", schedule="manual")
        _, rep = audit([r, ida])
        self.assertIn("**Proxy:** 1 runs, 1.5 h (AR 2027 1.5 h). Time, not cost.", render.daily_log(rep))

    def test_cron_mismatch_is_a_health_line(self):
        _, rep = audit([repo("NC 2025", daily(1, 1, lambda k: fresh()), schedule="27 4 * * *", cron_live=["0 4 * * *"])])
        self.assertIn("NC 2025: live `0 4 * * *`, jurisdictions.yml `27 4 * * *`", render.daily_log(rep))

    def test_unreadable_repo_is_named_and_keeps_its_items(self):
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback()))])
        broken = repo("VI", [], errors=["run history: HTTP 502: Server Error"])
        s2, rep = audit([broken], now=NOW + dt.timedelta(days=1), state=s1)
        self.assertIn("VI: run history: HTTP 502: Server Error", rep["unreadable"])
        self.assertEqual(list(s2["items"]), list(s1["items"]))


class BadDays(unittest.TestCase):
    def test_streak_items_survive_slimmed_verdicts(self):
        """The newest bad run is 10+ days old: its verdict is stored slim, the items still build."""
        s1, rep1 = audit([repo("VI", daily(1, 3, lambda k: fallback()))])
        self.assertEqual(len(rep1["new_items"]), 1)
        s2, _ = audit([repo("VI", [])], now=NOW + dt.timedelta(days=10), state=s1)
        s3, rep3 = audit([repo("VI", [])], now=NOW + dt.timedelta(days=11), state=s2)
        self.assertEqual(rep3["new_items"], [])
        item = s3["items"]["stale:org/vi-scraper"]
        self.assertIn("data not updated", item["what"])
        self.assertEqual(item["evidence"], "https://example/run/3")
        self.assertEqual(sorted(s3["verdicts"]["org/vi-scraper"]["3"]),
                         sorted(["id", "event", "scheduled", "created_at", "result", "final", "reason", "html_url", "via",
                                 "cause"]))

    def test_unreadable_jurisdictions_keeps_everything(self):
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback()))])
        facts = {"now": iso(NOW), "jurisdictions_error": "HTTP 502", "repos": []}
        s2, rep = judge(facts, SETTINGS, s1, NOW + dt.timedelta(days=1))
        for key in ("items", "cleared", "verdicts"):
            self.assertEqual(s2[key], s1[key])
        self.assertEqual(s2["last_run"], s1["last_run"])
        self.assertEqual(rep["new_items"], [])
        self.assertIn("Couldn't read jurisdictions.yml", render.daily_log(rep))

    def test_failed_summary_fetch_is_retried(self):
        r = run(1, "2026-12-10T05:00:00")
        r["summary_error"], r["fetch_failed"] = "summary could not be fetched", True
        s1, rep1 = audit([repo("VI", [r])])
        self.assertEqual(s1["verdicts"].get("org/vi-scraper"), {})  # not final: nothing saved as unknown
        self.assertIn("result unknown", " ".join(l for x in rep1["runs"] for l in x["lines"]))
        r2 = dict(r, summary=fresh(), summary_error=None, fetch_failed=False)
        s2, _ = audit([repo("VI", [r2])], now=NOW + dt.timedelta(hours=24), state=s1)
        self.assertEqual(s2["verdicts"]["org/vi-scraper"]["1"]["result"], "updated")
        # after two days the unknown is kept as final, so it stops being fetched
        s3, _ = audit([repo("VI", [r])], now=NOW + dt.timedelta(hours=60))
        self.assertTrue(s3["verdicts"]["org/vi-scraper"]["1"]["final"])

    def test_unreadable_jurisdictions_day_says_not_checked(self):
        """Nothing was read: no section may look like a quiet day, the open items stay open."""
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback()))])
        sunday = NOW + dt.timedelta(days=(6 - NOW.weekday()) % 7 or 7)
        facts = {"now": iso(sunday), "jurisdictions_error": "HTTP 502: Bad Gateway", "repos": []}
        s2, rep = judge(facts, SETTINGS, s1, sunday)
        log = render.daily_log(rep)
        lines = {l.split(":**")[0].strip("*- "): l for l in log.splitlines() if l.startswith("**")}
        for section in ("Needs you", "Runs", "New bills (recorded by format)", "Proxy", "Health"):
            self.assertIn("not checked", lines[section], section)
        self.assertIn("1 open from before, kept open", lines["Needs you"])
        for quiet in ("none finished", "nothing to report", "no runs through the proxy", "every live cron matches",
                      "all inputs read", "nothing new"):
            self.assertNotIn(quiet, log)
        self.assertEqual(list(s2["items"]), ["stale:org/vi-scraper"])
        self.assertIsNone(render.needs_you(rep))
        week = render.weekly(rep)
        self.assertIn("not checked today", week)
        self.assertIn("data not updated", week)

    def test_failed_inputs_say_not_checked(self):
        """One repo's run history, one workflow file, one proxy run's jobs unreadable: each section names them."""
        ok = repo("OH", daily(1, 1, lambda k: fresh()))
        no_history = repo("PA", [], errors=["run history: HTTP 502: Bad Gateway"])
        no_cron = repo("NJ", daily(10, 1, lambda k: fresh()), cron_live=None,
                       errors=["workflow file: HTTP 502: Bad Gateway"])
        jobs_lost = daily(20, 1, lambda k: fresh())
        jobs_lost[0].update(runner_name=None, jobs_failed=True)
        proxy = repo("AR 2027", jobs_lost, runner="proxy", session="2027", state="ar",
                     errors=["jobs of run 20: HTTP 502: Bad Gateway"])
        _, rep = audit([ok, no_history, no_cron, proxy])
        log = render.daily_log(rep)
        self.assertIn("**Runs not checked** (run history unreadable; their open items kept): PA", log)
        self.assertIn("not checked (run history unreadable): PA", log)
        self.assertIn("Not checked (run or job history unreadable): AR 2027", log)
        self.assertNotIn("no runs through the proxy since the last log", log)
        health = next(l for l in log.splitlines() if l.startswith("**Health:**"))
        self.assertIn("some inputs unreadable", health)
        self.assertIn("live cron not checked (workflow file unreadable): NJ", health)
        self.assertIn("every other live cron matches", health)
        self.assertNotIn("all inputs read", health)

    def test_unreadable_warning_history_is_retried(self):
        """No summary and warning_history.json unreadable: not saved as a final unknown for 48 h."""
        r = run(1, "2026-12-10T05:00:00")
        bad = dict(errors=["warning_history.json: HTTP 502: Bad Gateway"])
        s1, rep1 = audit([repo("VI", [r], **bad)])
        self.assertEqual(s1["verdicts"].get("org/vi-scraper"), {})
        self.assertIn("warning_history.json couldn't be read", " ".join(l for x in rep1["runs"] for l in x["lines"]))
        wh = {"2026-12-10": {"failure_type": "NONE"}}
        s2, _ = audit([repo("VI", [r], warning_history=wh)], now=NOW + dt.timedelta(hours=24), state=s1)
        self.assertEqual(s2["verdicts"]["org/vi-scraper"]["1"]["result"], "updated")
        s3, _ = audit([repo("VI", [r], **bad)], now=NOW + dt.timedelta(hours=60))
        self.assertTrue(s3["verdicts"]["org/vi-scraper"]["1"]["final"])

    def test_removed_repo_items_close_as_no_longer_checked(self):
        """A repo dropped from jurisdictions.yml: named in the log, its item closed, never "cleared"."""
        sunday = NOW + dt.timedelta(days=(6 - NOW.weekday()) % 7 or 7)
        morning = iso(sunday - dt.timedelta(hours=15))[:-1]
        oh = lambda: repo("OH", daily(10, 3, lambda k: fresh()) + daily(40, 1, lambda k: fresh(), end=morning))
        nj = lambda: repo("NJ", daily(20, 1, lambda k: fresh(), end=morning))
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback())), repo("OH", daily(10, 3, lambda k: fresh()))])
        self.assertIn("stale:org/vi-scraper", s1["items"])
        s2, rep = audit([oh(), nj()], now=sunday, state=s1)
        log = render.daily_log(rep)
        self.assertIn("**The auditor's list from jurisdictions.yml, since the last run:** added: NJ; "
                      "no longer listed, not checked: VI.", log)
        self.assertIn("Closed, not fixed: VI: data not updated", log)
        self.assertIn("no longer checked (not in the auditor's list from jurisdictions.yml)", log)  # review #467, 4
        self.assertNotIn("removed from jurisdictions.yml", log)
        self.assertEqual(s2["items"], {})
        self.assertEqual(s2["cleared"], {})
        self.assertIn("stale:org/vi-scraper", s2["closed"])
        week = render.weekly(rep)
        self.assertNotIn("Cleared this week", week)
        self.assertIn("No longer checked this week** (not in the auditor's list from jurisdictions.yml", week)
        self.assertEqual(sorted(s2["repos"]), ["org/nj-scraper", "org/oh-scraper"])
        # the next day: nothing to repeat
        _, rep3 = audit([oh(), nj()], now=sunday + dt.timedelta(hours=12), state=s2)
        self.assertEqual((rep3["list_added"], rep3["list_removed"]), ([], []))

    def test_no_list_changes_from_a_state_without_a_repo_list(self):
        """Review #467, 1: the live state.json has no "repos", and its verdicts include sessions archived days
        before (#451, #459). Today's list is saved and nothing is compared; the next run compares."""
        archived = repo("AZ 57th", daily(30, 2, lambda k: fresh(), end="2026-12-06T05:00:00"))
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback())), repo("OH", daily(10, 3, lambda k: fresh())),
                       archived])
        del s1["repos"]
        s2, rep = audit([repo("OH", daily(10, 3, lambda k: fresh())), repo("NJ", daily(20, 1, lambda k: fresh()))],
                        now=NOW + dt.timedelta(days=1), state=s1)
        self.assertEqual((rep["list_added"], rep["list_removed"]), ([], []))
        self.assertEqual(rep["list_first"], 2)
        self.assertIn("the auditor's list (2 repos) is saved for the first time", render.daily_log(rep))
        # VI and AZ aren't checked today, whatever the last list was: their open items close, not fixed
        self.assertEqual(sorted(it["name"] for it in rep["closed_items"]), ["AZ 57th", "VI"])
        self.assertEqual(sorted(s2["repos"]), ["org/nj-scraper", "org/oh-scraper"])
        _, rep = audit([repo("OH", daily(10, 3, lambda k: fresh()))], now=NOW + dt.timedelta(days=2), state=s2)
        self.assertEqual((rep["list_added"], rep["list_removed"], rep["list_first"]), ([], ["NJ"], None))

    def test_no_list_changes_when_jurisdictions_unreadable(self):
        s1, _ = audit([repo("VI", daily(1, 3, lambda k: fallback()))])
        facts = {"now": iso(NOW), "jurisdictions_error": "HTTP 502", "repos": []}
        s2, rep = judge(facts, SETTINGS, s1, NOW + dt.timedelta(days=1))
        self.assertEqual((rep["list_added"], rep["list_removed"], rep["closed_items"]), ([], [], []))
        self.assertEqual(s2["repos"], s1["repos"])
        self.assertEqual(s2["closed"], {})

    def test_a_repo_put_back_reopens_its_closed_item(self):
        """Review #467, 3: removed, then put back within 14 days with the same problem: its item reopens with
        its old opened_at and since, isn't posted as new, and isn't left under "No longer checked"."""
        vi = lambda end: repo("VI", daily(1, 3, lambda k: fallback(), end=end))  # noqa: E731
        oh = lambda: repo("OH", daily(10, 3, lambda k: fresh()))  # noqa: E731
        s1, _ = audit([vi("2026-12-10T05:00:00"), oh()])
        first = s1["items"]["stale:org/vi-scraper"]
        s2, _ = audit([oh()], now=NOW + dt.timedelta(days=1), state=s1)
        self.assertIn("stale:org/vi-scraper", s2["closed"])
        back = repo("VI", daily(1, 3, lambda k: fallback(), end="2026-12-10T05:00:00")
                    + daily(50, 2, lambda k: fallback(), end="2026-12-13T05:00:00"))
        s3, rep = audit([back, oh()], now=NOW + dt.timedelta(days=3), state=s2)
        it = s3["items"]["stale:org/vi-scraper"]
        self.assertEqual((it["opened_at"], it["since"]), (first["opened_at"], first["since"]))
        self.assertNotIn("VI", [i["name"] for i in rep["new_items"]])
        self.assertEqual(s3["closed"], {})
        self.assertEqual(rep["list_added"], ["VI"])
        # Tamara, 12-10: still broken when it's checked again, so it needs fixing now: posted as "Back".
        self.assertEqual([i["name"] for i in rep["back_items"]], ["VI"])
        self.assertIn("- Back: **VI: data not updated", render.needs_you(rep))
        self.assertIn("(back since at least 2026-12-08;", render.needs_you(rep))  # unchecked while off the list

    def test_a_problem_back_after_clearing_is_posted_as_back(self):
        """Tamara, 12-10: Needs you is only what needs fixing now. A problem that clears (fixed itself: daily
        log and weekly summary only) and comes back within 2 runs is the same item, not a new one, but it needs
        fixing again: the Needs-you post lists it as "Back", with when it came back and when it first opened.
        (DC on 12-04 and PA on 12-02 came back with no post.)"""
        bad = lambda i0, end: failing(i0, 3, "ValueError: broken", end=end)  # noqa: E731
        runs = bad(1, "2026-12-03T05:00:00")
        s1, rep = audit([repo("XX", runs)], now=at("2026-12-03T20:00:00"))
        self.assertEqual([i["name"] for i in rep["new_items"]], ["XX"])
        opened_at = s1["items"]["stale:org/xx-scraper"]["opened_at"]
        runs += daily(10, 1, lambda _: fresh(), end="2026-12-04T05:00:00")
        s2, rep = audit([repo("XX", runs)], now=at("2026-12-04T20:00:00"), state=s1)
        self.assertEqual(rep["open_items"], [])
        self.assertIsNone(render.needs_you(rep))  # cleared: no post
        # Tamara, 12-10: named in the daily log on the day it clears ("cleared": the auditor can't tell who fixed it)
        cleared_line = ("**Cleared:** XX: failed at least 3 scheduled runs in a row: `ValueError: broken` (open since "
                        "2026-12-03); no longer in Needs you.")
        self.assertIn(cleared_line, render.daily_log(rep))
        runs += bad(20, "2026-12-07T05:00:00")
        for day, n in (("2026-12-05", 5), ("2026-12-06", 6)):  # 1 and 2 failures back: not a streak yet
            s2, rep = audit([repo("XX", runs[:n])], now=at(f"{day}T20:00:00"), state=s2)
            self.assertIsNone(render.needs_you(rep))
            self.assertNotIn("**Cleared:**", render.daily_log(rep))  # only on the day it clears
        s3, rep = audit([repo("XX", runs)], now=at("2026-12-07T20:00:00"), state=s2)
        self.assertEqual(rep["new_items"], [])
        back, = rep["back_items"]
        self.assertEqual((back["name"], back["opened_at"], back["back_since"][:10]), ("XX", opened_at, "2026-12-05"))
        post = render.needs_you(rep)
        self.assertIn("- Back: **XX: failed 3 scheduled runs in a row: `ValueError: broken`** "
                      "(back since 2026-12-05; first opened 2026-12-03)", post)
        self.assertIn("**Needs you:** 1 back, 1 open (see the Needs you issue).", render.daily_log(rep))
        # The next day it's simply still open: no second post.
        runs += bad(30, "2026-12-08T05:00:00")[-1:]
        _, rep = audit([repo("XX", runs)], now=at("2026-12-08T20:00:00"), state=s3)
        self.assertEqual(rep["back_items"], [])
        self.assertIsNone(render.needs_you(rep))

    def test_new_bills_reported_goes_with_its_repo(self):
        """Review #467, 5: a repo no longer listed leaves new_bills_reported; an unreadable list keeps it."""
        ct = repo("CT 2025", daily(40, 1, lambda k: fresh()), session="2025", state="ct",
                  new_bills_seen={"2026-12-10": 5})
        oh = lambda: repo("OH", daily(10, 3, lambda k: fresh()))  # noqa: E731
        s1, _ = audit([ct, oh()])
        self.assertIn("org/ct-2025-scraper", s1["new_bills_reported"])
        facts = {"now": iso(NOW), "jurisdictions_error": "HTTP 502", "repos": []}
        s2, _ = judge(facts, SETTINGS, s1, NOW + dt.timedelta(hours=12))
        self.assertIn("org/ct-2025-scraper", s2["new_bills_reported"])
        s3, _ = audit([oh()], now=NOW + dt.timedelta(days=1), state=s2)
        self.assertNotIn("org/ct-2025-scraper", s3["new_bills_reported"])

    def test_unreadable_list_on_the_first_run_saves_no_list(self):
        """Review #467, 2: jurisdictions.yml unreadable on the very first run saves no list (not an empty one),
        so the next good run saves it instead of naming every repo as added."""
        facts = {"now": iso(NOW), "jurisdictions_error": "HTTP 502", "repos": []}
        s1, _ = judge(facts, SETTINGS, None, NOW)
        self.assertNotIn("repos", s1)
        s2, rep = audit([repo("OH", daily(10, 3, lambda k: fresh())), repo("NJ", daily(20, 1, lambda k: fresh()))],
                        now=NOW + dt.timedelta(days=1), state=s1)
        self.assertEqual((rep["list_added"], rep["list_removed"], rep["list_first"]), ([], [], 2))
        self.assertEqual(sorted(s2["repos"]), ["org/nj-scraper", "org/oh-scraper"])

    def test_daily_log_is_posted_last(self):
        import auditor

        class Api:
            def __init__(self): self.posts = []
            def get(self, path):
                return [{"number": 1 if "daily-log" in path else 2}]
            def post(self, path, body): self.posts.append((path, body["body"]))

        api = Api()
        auditor.post(api, "o/r", {"daily-log.md": "LOG", "needs-you.md": "NEEDS", "weekly.md": "WEEK"})
        self.assertEqual([b for _, b in api.posts], ["NEEDS", "WEEK", "LOG"])


class Settings(unittest.TestCase):
    def test_example_file_is_clean(self):
        self.assertEqual(settings_mod.check(SETTINGS), [])

    def test_mistakes_are_reported_not_skipped(self):
        doc = {"defaults": {"missed_run_log_hours": 30}, "groups": {"g": {"quiet_days": 9}},
               "states": {"gu": {"groups": ["nope"], "quiet_dayz": 3}, "mp": {"quiet_days": "21", "why": "x"}}}
        problems = settings_mod.check(doc)
        self.assertIn("group g: sets quiet_days without a `why`", problems)
        self.assertIn("state gu: unknown setting `quiet_dayz`", problems)
        self.assertIn("state gu: unknown group `nope`", problems)
        self.assertIn("state mp: `quiet_days` has the wrong type ('21')", problems)

    def test_resolution_order_and_runner_group(self):
        vals, src = settings_mod.resolve(SETTINGS, "gu", None, "proxy")
        self.assertEqual(vals["quiet_days"], 45)
        self.assertEqual(src["quiet_days"], "group slow-territory")
        self.assertTrue(vals["report_proxy_use"])
        vals, src = settings_mod.resolve(SETTINGS, "mp", None, "github")
        self.assertEqual((vals["quiet_days"], src["quiet_days"]), (21, "state mp"))
        self.assertFalse(vals["report_proxy_use"])
        vals, _ = settings_mod.resolve(SETTINGS, "ma", "194th", "self-hosted")
        self.assertEqual(vals["missed_run_note"], "Ida offline?")

    def test_custom_value_is_shown_where_it_changes_the_outcome(self):
        doc = copy.deepcopy(SETTINGS)
        doc["states"]["pa"] = {"not_updated_needs_you": 2, "why": "test"}
        _, rep = audit([repo("PA", daily(1, 2, lambda k: fallback()))], settings_doc=doc)
        self.assertEqual(rep["new_items"][0]["setting"], "not_updated_needs_you = 2 (state pa)")
        self.assertIn("Custom setting: not_updated_needs_you = 2 (state pa)", render.needs_you(rep))


# ------------------------------------------------------------------ failure causes (12-10)

import cause  # noqa: E402

# The last exception lines of the real 12-08 failures (job logs read 2026-12-10).
AK_429 = "scrapelib.HTTPError: 429 while retrieving https://www.akleg.gov/basis/Journal/Pages/34?Chamber=H&Bill=HB53&Page=00786#AM65"
WI_429 = "scrapelib.HTTPError: 429 while retrieving https://docs.legis.wisconsin.gov/2025/related/fe/sb23"
NY_API = "openstates.exceptions.CommandError: no sessions from NewYork.get_session_list()"
MO_XML = "lxml.etree.XMLSyntaxError: EntityRef: expecting ';', line 11, column 131"
STEP = "Run scraper action"


def failing(i0, days, line, end="2026-12-10T05:00:00"):
    """Scheduled runs that failed before writing a summary, with this last exception line in their logs."""
    runs = daily(i0, days, lambda k: None, end=end)
    for r in runs:
        r["conclusion"] = "failure"
        r["failure"] = {"line": line, "step": STEP, "log_error": None}
    return runs


class FailureCauses(unittest.TestCase):
    def test_last_exception_line(self):
        log = "\n".join([
            "2026-12-08T20:49:53.1112425Z Traceback (most recent call last):",
            "2026-12-08T20:49:53.1134676Z     raise HTTPError(resp)",
            "2026-12-08T20:49:53.1135716Z " + AK_429,
            "2026-12-08T20:50:22.1575084Z Removing HTTP extra header",
            "2026-12-08T20:50:23.0000000Z Error: Process completed with exit code 1.",
        ])
        self.assertEqual(cause.last_exception(log), AK_429)
        self.assertIsNone(cause.last_exception("2026-12-08T20:50:23.0000000Z Error: Process completed with exit code 1."))
        long = cause.last_exception("ValueError: " + "x" * 5000)
        self.assertEqual(len(long), cause.MAX_KEEP)
        self.assertEqual(len(cause.short(long)), cause.MAX_LINE)
        self.assertTrue(cause.short(long).endswith("…"))

    def test_exceptions_without_error_in_their_names(self):
        """Review #464, 2: the line that ends a traceback, whatever the exception is called; a handled error
        logged earlier doesn't win."""
        def tb(*end):
            return "\n".join(["2026-12-08T10:00:00.0000000Z ValueError: handled earlier, logged and skipped",
                              "2026-12-08T10:00:01.0000000Z Traceback (most recent call last):",
                              '2026-12-08T10:00:01.0000000Z   File "/opt/x.py", line 3, in <module>',
                              "2026-12-08T10:00:01.0000000Z     raise Boom()"] + [f"2026-12-08T10:00:01.0000000Z {e}" for e in end]
                             + ["2026-12-08T10:00:02.0000000Z Error: Process completed with exit code 1."])
        self.assertEqual(cause.last_exception(tb("openstates.exceptions.EmptyScrape")), "openstates.exceptions.EmptyScrape")
        self.assertEqual(cause.last_exception(tb("requests.exceptions.ReadTimeout: HTTPSConnectionPool(host='x.gov', port=443): Read timed out.")),
                         "requests.exceptions.ReadTimeout: HTTPSConnectionPool(host='x.gov', port=443): Read timed out.")
        self.assertEqual(cause.last_exception(tb("socket.timeout: timed out")), "socket.timeout: timed out")
        self.assertEqual(cause.last_exception(tb("requests.exceptions.TooManyRedirects: Exceeded 30 redirects.")),
                         "requests.exceptions.TooManyRedirects: Exceeded 30 redirects.")
        interleaved = tb("04:59:26 INFO openstates: save bill SB 806", "scrapelib.HTTPError: 500 while retrieving https://x.gov/a")
        self.assertEqual(cause.last_exception(interleaved), "scrapelib.HTTPError: 500 while retrieving https://x.gov/a")
        self.assertEqual(cause.cause_key({"line": "socket.timeout: timed out"}), "socket.timeout: timed out")
        self.assertEqual(cause.cause_key({"line": "openstates.exceptions.EmptyScrape"}), "openstates.exceptions.EmptyScrape")

    def test_only_the_failed_steps_lines_are_read(self):
        """Review #464, second 2: a traceback the scrape step caught and logged is not the cause of a later
        step's failure (a rejected push). The window comes from the failed step's times in the jobs API."""
        import fetch
        log = "\n".join([
            "2026-12-09T10:00:01.1000000Z ##[group]Run chihacknight/govbot/actions/scrape@main",
            "2026-12-09T10:02:00.1000000Z Traceback (most recent call last):",
            '2026-12-09T10:02:00.1000000Z   File "/opt/x.py", line 3, in <module>',
            "2026-12-09T10:02:00.1000000Z ValueError: caught, logged and skipped",
            "2026-12-09T10:04:59.9000000Z scrape finished",
            "2026-12-09T10:05:00.2000000Z ##[group]Run git push",
            "2026-12-09T10:05:03.0000000Z  ! [rejected]        main -> main (fetch first)",
            "2026-12-09T10:05:03.0000000Z error: failed to push some refs",
            "2026-12-09T10:05:03.1000000Z ##[error]Process completed with exit code 1.",
        ])
        self.assertEqual(cause.last_exception(log), "ValueError: caught, logged and skipped")
        self.assertIsNone(cause.last_exception(log, ("2026-12-09T10:05:00", "2026-12-09T10:05:03")))
        self.assertEqual(cause.last_exception(log, ("2026-12-09T10:00:01", "2026-12-09T10:05:00")),
                         "ValueError: caught, logged and skipped")

        class Api:
            def get(self, path):
                return {"jobs": [{"id": 7, "status": "completed", "conclusion": "failure", "started_at": None,
                                  "completed_at": None, "runner_name": None, "labels": [], "steps": [
                                      {"name": "Run scraper action", "conclusion": "success",
                                       "started_at": "2026-12-09T10:00:01Z", "completed_at": "2026-12-09T10:05:00Z"},
                                      {"name": "Push", "conclusion": "failure",
                                       "started_at": "2026-12-09T10:05:00Z", "completed_at": "2026-12-09T10:05:03Z"}]}]}

            def job_log(self, repo, job_id):
                return log
        rec = fetch._jobs(Api(), "o/r", 1)
        self.assertEqual(rec["failed_window"], ("2026-12-09T10:05:00", "2026-12-09T10:05:03", True))
        failure = fetch._failure(Api(), "o/r", rec)
        self.assertEqual(failure, {"line": None, "step": "Push", "log_error": None, "retry": False})
        self.assertEqual(cause.cause_key(failure), "no exception; failed in step Push")

    def test_log_lines_inside_a_traceback_are_not_the_exception(self):
        """Review #464, second 6: "WARNING:scrapelib:sleeping 10 s" printed inside a traceback isn't the
        exception; the line that is still is."""
        log = "\n".join(["2026-12-08T10:00:01.0000000Z Traceback (most recent call last):",
                         '2026-12-08T10:00:01.0000000Z   File "/opt/x.py", line 3, in <module>',
                         "2026-12-08T10:00:01.0000000Z WARNING:scrapelib:sleeping for 10 seconds before retry",
                         "2026-12-08T10:00:01.0000000Z INFO:openstates:save bill SB 806",
                         "2026-12-08T10:00:11.0000000Z 10:00:11 INFO scrapelib: GET - https://x.gov/a",
                         "2026-12-08T10:00:12.0000000Z scrapelib.HTTPError: 500 while retrieving https://x.gov/a"])
        self.assertEqual(cause.last_exception(log), "scrapelib.HTTPError: 500 while retrieving https://x.gov/a")
        for name in ("WARNING", "INFO", "Retrying", "openstates.scrape"):
            self.assertFalse(cause.exception_shaped(name), name)
        for name in ("scrapelib.HTTPError", "socket.timeout", "socket.gaierror", "KeyError", "SystemExit",
                     "openstates.exceptions.EmptyScrape", "lxml.etree.XMLSyntaxError", "StopIteration"):
            self.assertTrue(cause.exception_shaped(name), name)

    def test_addresses_and_temp_paths_dont_split_a_cause(self):
        """Review #464, third 3: an object's address or a temp file differs every run; one cause stays one."""
        lines = ["TypeError: 'NoneType' object at 0x7f8b2c1d9e50 is not subscriptable",
                 "TypeError: 'NoneType' object at 0x7fa01bcde3f0 is not subscriptable"]
        self.assertEqual({cause.cause_key({"line": x}) for x in lines},
                         {"TypeError: 'NoneType' object at <addr> is not subscriptable"})
        paths = ["FileNotFoundError: [Errno 2] No such file or directory: '/tmp/tmpk3j_x9ab/bills.json'",
                 "FileNotFoundError: [Errno 2] No such file or directory: '/tmp/tmpzq81wcde/bills.json'"]
        self.assertEqual({cause.cause_key({"line": x}) for x in paths},
                         {"FileNotFoundError: [Errno #] No such file or directory: '<tmp>'"})

    def test_githubs_error_line_never_ends_a_traceback(self):
        """Review #464, third 4: after a traceback whose exception is a __main__ class, or isn't readable,
        GitHub's "Error: Process completed with exit code 1." is never taken for the cause."""
        def tb(*lines):
            return "\n".join(["2026-12-08T10:00:01.0000000Z Traceback (most recent call last):",
                              '2026-12-08T10:00:01.0000000Z   File "/opt/scrape.py", line 9, in <module>',
                              "2026-12-08T10:00:01.0000000Z     raise ScrapeAbort('no bills found')"]
                             + [f"2026-12-08T10:00:01.0000000Z {x}" for x in lines]
                             + ["2026-12-08T10:00:02.0000000Z ##[error]Process completed with exit code 1.",
                                "2026-12-08T10:00:02.0000000Z Error: Process completed with exit code 1."])
        self.assertEqual(cause.last_exception(tb("ScrapeAbort: no bills found")), "ScrapeAbort: no bills found")
        self.assertIsNone(cause.last_exception(tb("killed")))
        caught_first = ("2026-12-08T09:00:00.0000000Z Traceback (most recent call last):\n"
                        "2026-12-08T09:00:00.0000000Z ValueError: caught earlier\n") + tb("killed")
        self.assertIsNone(cause.last_exception(caught_first))

    def test_the_step_befores_last_second_isnt_read(self):
        """Review #464, third 5: times are whole seconds; a traceback caught in the scrape step's last second
        (the push step's first) doesn't name the push's failure."""
        log = "\n".join(["2026-12-09T10:05:00.1000000Z Traceback (most recent call last):",
                         "2026-12-09T10:05:00.1000000Z ValueError: caught in the scrape step's last second",
                         "2026-12-09T10:05:00.6000000Z ##[group]Run git push",
                         "2026-12-09T10:05:03.0000000Z error: failed to push some refs"])
        self.assertEqual(cause.last_exception(log, ("2026-12-09T10:05:00", "2026-12-09T10:05:03")),
                         "ValueError: caught in the scrape step's last second")
        self.assertIsNone(cause.last_exception(log, ("2026-12-09T10:05:00", "2026-12-09T10:05:03", True)))
        import fetch

        class Api:
            def get(self, path):
                return {"jobs": [{"id": 7, "status": "completed", "conclusion": "failure", "steps": [
                    {"name": "Set up job", "conclusion": "success",
                     "started_at": "2026-12-09T10:00:00Z", "completed_at": "2026-12-09T10:00:01Z"},
                    {"name": "Push", "conclusion": "failure",
                     "started_at": "2026-12-09T10:00:02Z", "completed_at": "2026-12-09T10:00:03Z"}]}]}
        self.assertEqual(fetch._jobs(Api(), "o/r", 1)["failed_window"],
                         ("2026-12-09T10:00:02", "2026-12-09T10:00:03", False))  # a gap: the second is read

    def test_one_word_scraper_names_group(self):
        """Review #464, 3: a core change breaking every session list is one cause, one-word state or not."""
        keys = {cause.cause_key({"line": f"openstates.exceptions.CommandError: no sessions from {n}.get_session_list()"})
                for n in ("Alaska", "Ohio", "Texas", "NewYork", "NorthCarolina")}
        self.assertEqual(keys, {"openstates.exceptions.CommandError: no sessions from <scraper>.get_session_list()"})
        # a dotted module path isn't a scraper name
        self.assertEqual(cause.cause_key({"line": "ModuleNotFoundError: No module named 'scrapers.ohio'"}),
                         "ModuleNotFoundError: No module named 'scrapers.ohio'")

    def test_a_network_error_reading_a_log_never_stops_the_audit(self):
        """Review #464, 4: a reset connection, a timeout or a redirect with no location is a read error."""
        import fetch
        import github_api
        from unittest import mock

        class Api:
            calls = 0

            def get(self, path):
                if path.endswith("/jobs?filter=latest&per_page=100"):
                    return {"jobs": [{"id": 7, "status": "completed", "conclusion": "failure", "started_at": None,
                                      "completed_at": None, "runner_name": None, "labels": [],
                                      "steps": [{"name": STEP, "conclusion": "failure",
                                                 "started_at": "2026-12-10T04:00:10Z",
                                                 "completed_at": "2026-12-10T04:30:00Z"}]}]}
                if "/artifacts" in path:
                    return {"artifacts": []}
                return {"state": "active"}

            def get_pages(self, path, key, max_pages=5):
                if "openstates-scrape.yml/runs" in path:
                    return [{"id": 1, "event": "schedule", "status": "completed", "conclusion": "failure",
                             "created_at": "2026-12-10T04:00:00Z", "html_url": "u", "run_started_at": None}]
                return []

            def raw(self, repo, path, ref=None, max_bytes=None):
                raise github_api.ApiError(404, "Not Found")

            def job_log(self, repo, job_id):
                raise ConnectionResetError(54, "Connection reset by peer")

        r = fetch.fetch_repo(Api(), repo("XX", []), NOW, "2026-12-09T00:00:00Z", set())
        self.assertEqual(r["runs"][0]["failure"]["log_error"], "ConnectionResetError: [Errno 54] Connection reset by peer")

        gh = github_api.GitHub(token=None)
        with mock.patch.object(gh, "_open", return_value=(302, {}, b"")):
            with self.assertRaises(github_api.ApiError):
                gh.job_log("o/r", 7)
        with mock.patch.object(gh, "_open", return_value=(302, {"Location": "https://blob/x"}, b"")), \
                mock.patch("urllib.request.urlopen", side_effect=TimeoutError("timed out")):
            with self.assertRaises(github_api.ApiError):
                gh.job_log("o/r", 7)

    def test_a_renamed_repo_s_artifacts_and_logs_are_read_with_the_token(self):
        """12-12: vi-legislation was renamed to vi-36-scraper. Under the old name the API answers 301 to
        api.github.com/repositories/<id>/..., then 302 to blob storage. The first is followed with our token,
        only the second without it (it was a 401 before)."""
        import io
        import zipfile
        import github_api
        from unittest import mock
        whole = io.BytesIO()
        with zipfile.ZipFile(whole, "w") as z:
            z.writestr("audit-summary.json", "{}")
        moved = "https://api.github.com/repositories/1104896345/actions/artifacts/1/zip"
        answers = {"https://api.github.com/repos/o/vi-legislation/actions/artifacts/1/zip": (301, {"Location": moved}, b""),
                   moved: (302, {"Location": "https://blob/x"}, b"")}
        gh = github_api.GitHub(token="t")
        opened = []

        def fake_open(url, follow=True, **kw):
            opened.append(url)
            return answers[url]

        class Blob(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

        with mock.patch.object(gh, "_open", side_effect=fake_open), \
                mock.patch("urllib.request.urlopen", return_value=Blob(whole.getvalue())) as blob:
            self.assertEqual(gh.artifact_file("o/vi-legislation", 1, "audit-summary.json"), b"{}")
        self.assertEqual(opened, ["https://api.github.com/repos/o/vi-legislation/actions/artifacts/1/zip", moved])
        self.assertEqual(blob.call_args[0][0], "https://blob/x")  # only blob storage without the token

        logs = "https://api.github.com/repositories/1104896345/actions/jobs/7/logs"
        answers.update({"https://api.github.com/repos/o/vi-legislation/actions/jobs/7/logs": (301, {"Location": logs}, b""),
                        logs: (200, {}, b"the log")})
        with mock.patch.object(gh, "_open", side_effect=fake_open):
            self.assertEqual(gh.job_log("o/vi-legislation", 7), "the log")

    def test_a_cut_artifact_download_never_stops_the_audit(self):
        """Review #464, second 7: a dropped connection or a truncated zip reading a summary is a read error."""
        import http.client
        import io
        import zipfile
        import github_api
        from unittest import mock
        gh = github_api.GitHub(token=None)
        moved = (302, {"Location": "https://blob/x"}, b"")
        with mock.patch.object(gh, "_open", return_value=moved), \
                mock.patch("urllib.request.urlopen", side_effect=ConnectionResetError(54, "reset")):
            with self.assertRaises(github_api.ApiError):
                gh.artifact_file("o/r", 1, "audit-summary.json")
        with mock.patch.object(gh, "_open", return_value=moved), \
                mock.patch("urllib.request.urlopen", side_effect=http.client.IncompleteRead(b"PK")):
            with self.assertRaises(github_api.ApiError):
                gh.artifact_file("o/r", 1, "audit-summary.json")
        whole = io.BytesIO()
        with zipfile.ZipFile(whole, "w") as z:
            z.writestr("audit-summary.json", "{}" * 1000)
        for body in (whole.getvalue()[:60], b"not a zip"):
            with mock.patch.object(gh, "_open", return_value=(200, {}, body)):
                with self.assertRaises(github_api.ApiError):
                    gh.artifact_file("o/r", 1, "audit-summary.json")
        with mock.patch.object(gh, "_open", return_value=(200, {}, whole.getvalue())):
            self.assertEqual(gh.artifact_file("o/r", 1, "audit-summary.json"), b"{}" * 1000)

    def test_fleet_items_keep_their_cause_when_counts_change(self):
        """Review #464, 5: two fleet causes whose sizes swap keep their own items and start dates."""
        import judge as judge_mod
        e1, e2 = "ValueError: one", "KeyError: two"
        days1 = {n: e1 for n in ["AA", "BB", "CC", "DD"]} | {n: e2 for n in ["EE", "FF", "GG"]}
        days2 = {n: e1 for n in ["AA", "BB", "CC"]} | {n: e2 for n in ["DD", "EE", "FF", "GG"]}
        def repos_for(plan, i0, end):
            return [repo(n, failing(i0 + 10 * k, 3, line, end=end)) for k, (n, line) in enumerate(sorted(plan.items()))]
        state, _ = audit(repos_for(days1, 1000, "2026-12-07T05:00:00"), now=at("2026-12-07T20:00:00"))
        keys = {k: v["since"] for k, v in state["items"].items() if k.startswith("fleet:")}
        self.assertEqual(set(keys), {judge_mod.fleet_key(e1), judge_mod.fleet_key(e2)})
        state, _ = audit(repos_for(days2, 5000, "2026-12-10T05:00:00"), state=state)
        for e in (e1, e2):
            self.assertEqual(state["items"][judge_mod.fleet_key(e)]["since"], keys[judge_mod.fleet_key(e)])
        self.assertIn("ValueError: one", state["items"][judge_mod.fleet_key(e1)]["what"])

    def test_a_dead_proxy_through_connect_is_one_fleet_problem(self):
        """Review #464, second 5: requests' ProxyError has no https:// and its 407 comes after 200 characters;
        three states behind the same dead proxy are one cause."""
        def proxy_line(host, path):
            return (f"requests.exceptions.ProxyError: HTTPSConnectionPool(host='{host}', port=443): Max retries "
                    f"exceeded with url: {path} (Caused by ProxyError('Unable to connect to proxy', "
                    f"OSError('Tunnel connection failed: 407 Proxy Authentication Required')))")
        lines = {"AA": proxy_line("www.akleg.gov", "/basis/Bill/Detail/34?Root=HB%20%201"),
                 "BB": proxy_line("docs.legis.wisconsin.gov", "/2025/related/proposals/sb20"),
                 "CC": proxy_line("legislature.ohio.gov", "/legislation/136/hb1")}
        self.assertGreater(min(len(x) for x in lines.values()), cause.MAX_LINE)
        found = {n: cause.last_exception("2026-12-10T05:00:00.0000000Z " + x) for n, x in lines.items()}
        self.assertEqual({cause.cause_key({"line": x}) for x in found.values()}, {"requests.exceptions.ProxyError 407"})
        self.assertEqual(cause.cause_key({"line": "requests.exceptions.ProxyError: HTTPSConnectionPool(host='a.gov', "
                                                  "port=443): (Caused by ProxyError('Cannot connect to proxy.'))"}),
                         "requests.exceptions.ProxyError (proxy)")
        repos = [repo(n, failing(100 * k, 1, found[n])) for k, n in enumerate(sorted(found), 1)]
        _, rep = audit(repos)
        line, = rep["fleet"]
        self.assertIn("with the same error, `requests.exceptions.ProxyError 407` (AA, BB, CC): one fleet problem", line)
        shown = rep["runs"][0]["lines"][0]
        self.assertIn("…`", shown)  # the daily log shows 200 characters
        self.assertNotIn("Tunnel connection failed", shown)

    def test_shared_network_failures(self):
        """Review #464, 6: a dead proxy (407) is one fleet problem; the same 403 from three different sites is
        reported as possibly shared, not confirmed, and each still counts in its own streak."""
        sites = {"AA": "www.aa.gov", "BB": "legis.bb.gov", "CC": "cc.state.us"}
        proxy = [repo(n, failing(100 * k, 1, f"scrapelib.HTTPError: 407 while retrieving https://{h}/bills"))
                 for k, (n, h) in enumerate(sorted(sites.items()), 1)]
        _, rep = audit(proxy)
        self.assertEqual(len(rep["fleet"]), 1)
        self.assertIn("`scrapelib.HTTPError 407`", rep["fleet"][0])
        blocked = [repo(n, failing(100 * k, 3, f"scrapelib.HTTPError: 403 while retrieving https://{h}/bills"))
                   for k, (n, h) in enumerate(sorted(sites.items()), 1)]
        _, rep = audit(blocked)
        self.assertEqual(rep["fleet"], [])
        self.assertEqual(len(rep["possibly_shared"]), 1)
        self.assertIn("got `scrapelib.HTTPError` 403 from 3 different sites", rep["possibly_shared"][0])
        self.assertIn("not confirmed", rep["possibly_shared"][0])
        self.assertEqual(sorted(it["name"] for it in rep["new_items"]), ["AA", "BB", "CC"])
        self.assertIn("not shown to be separate either: the same status from different sites, above",
                      rep["separate_failures"][0])  # review #464, 9

    def test_cause_keys_of_the_real_failures(self):
        key = lambda line: cause.cause_key({"line": line, "step": STEP})
        self.assertEqual(key(AK_429), "scrapelib.HTTPError 429 www.akleg.gov")
        self.assertEqual(key(WI_429), "scrapelib.HTTPError 429 docs.legis.wisconsin.gov")
        self.assertEqual(key(NY_API), "openstates.exceptions.CommandError: no sessions from <scraper>.get_session_list()")
        self.assertEqual(key(MO_XML), "lxml.etree.XMLSyntaxError: EntityRef: expecting ';', line #, column #")
        self.assertEqual(cause.cause_key({"line": None, "step": STEP}), f"no exception; failed in step {STEP}")
        self.assertEqual(cause.cause_key(None), "log not read")

    def test_three_causes_on_one_day_are_not_a_fleet(self):
        """12-08: AK 34, NY 2025-2026 and WI 2025 failed for three different reasons."""
        repos = [repo("AK 34", failing(1, 3, AK_429), state="ak", session="34"),
                 repo("NY 2025-2026", failing(10, 3, NY_API), state="ny", session="2025-2026"),
                 repo("WI 2025", failing(20, 3, WI_429), state="wi", session="2025")]
        _, rep = audit(repos)
        self.assertEqual(rep["fleet"], [])
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["failed", "failed", "failed"])
        self.assertIn(AK_429, next(it["what"] for it in rep["new_items"] if it["name"] == "AK 34"))
        self.assertIn(NY_API, next(it["what"] for it in rep["new_items"] if it["name"] == "NY 2025-2026"))
        self.assertEqual(rep["separate_failures"],
                         ["3 repos failed on 2026-12-10 (AK 34, NY 2025-2026, WI 2025), each for its own reason: "
                          "not a fleet problem; see each one below."])
        lines = [l for x in rep["runs"] for l in x["lines"]]
        self.assertTrue(any(l.startswith(f"failed: `{WI_429}`") for l in lines))
        self.assertFalse(any("failed before recording a result" in l for l in lines))

    def test_each_for_its_own_reason_only_when_shown(self):
        """Review #464, 9: "each for its own reason" needs every cause known and none shared; two states
        sharing one (below the fleet threshold) or a log not read says so instead."""
        two_share = [repo("AA", failing(1, 1, "ValueError: same")), repo("BB", failing(10, 1, "ValueError: same")),
                     repo("CC", failing(20, 1, "KeyError: other"))]
        _, rep = audit(two_share)
        self.assertEqual(rep["fleet"], [])
        line, = rep["separate_failures"]
        self.assertNotIn("each for its own reason", line)
        self.assertIn("AA, BB share `ValueError: same` (2 states, under the 3 for a fleet problem)", line)
        unread = [repo("AA", failing(1, 1, "ValueError: one")), repo("BB", failing(10, 1, "KeyError: two")),
                  repo("CC", failing(20, 1, None))]
        unread[2]["runs"][0]["failure"] = {"line": None, "step": STEP, "log_error": "HTTP 403: Forbidden"}
        _, rep = audit(unread)
        line, = rep["separate_failures"]
        self.assertNotIn("each for its own reason", line)
        self.assertIn("cause unknown (their logs weren't read): CC", line)
        distinct = [repo("AA", failing(1, 1, "ValueError: one")), repo("BB", failing(10, 1, "KeyError: two")),
                    repo("CC", failing(20, 1, "OSError: three"))]
        _, rep = audit(distinct)
        self.assertIn("each for its own reason", rep["separate_failures"][0])

    def test_exception_lines_are_code(self):
        """Review #464, 10: an exception line is shown as written, never as markdown."""
        line = "KeyError: '__VIEWSTATE' on bill #123 for @someone"
        _, rep = audit([repo("XX", failing(1, 1, line))])
        self.assertIn(f"`{line}`", rep["runs"][0]["lines"][0])
        self.assertIn(f"`{line}`", render.daily_log(rep))
        self.assertEqual(cause.code("ValueError: a `b` c"), "``ValueError: a `b` c``")
        self.assertEqual(cause.code("`x`"), "`` `x` ``")
        self.assertEqual(cause.code("a\nb"), "`a b`")
        repos = [repo(n, failing(100 * k, 1, line)) for k, n in enumerate(["AA", "BB", "CC"], 1)]
        _, rep = audit(repos)
        self.assertIn(f"`{cause.cause_key({'line': line})}`", rep["fleet"][0])  # the key: digits taken out

    def test_generic_causes_are_never_a_confirmed_fleet_problem(self):
        """Review #464, second 3: three states failing the same way (no exception in the same step,
        cancelled, timed out, the same failure type) aren't shown to share an error."""
        for key, how in [(None, 'a failure in step "Run scraper action", with no exception in the logs'),
                         ("cancelled", "runs cancelled"), ("timed_out", "runs timed out")]:
            repos = [repo(n, failing(100 * k, 1, None)) for k, n in enumerate(["AA", "BB", "CC"], 1)]
            if key:
                for r in repos:
                    r["runs"][0]["conclusion"] = key
            _, rep = audit(repos)
            line, = rep["fleet"]
            self.assertNotIn("same error", line)
            self.assertNotIn("one fleet problem", line)
            self.assertIn(f"failed on 2026-12-10 the same way, {how} (AA, BB, CC), but a shared cause isn't confirmed", line)
        repos = [repo(n, failing(100 * k, 3, None)) for k, n in enumerate(["AA", "BB", "CC"], 1)]
        state, rep = audit(repos)
        it, = [i for i in rep["new_items"] if i["kind"] == "fleet"]
        self.assertIn("failing the same way", it["what"])
        self.assertIn("a shared cause isn't confirmed", it["what"])
        # Tamara, 12-10: an unconfirmed grouping keeps no failure out of a streak, so each state needs you too.
        self.assertEqual(sorted((i["name"], i["count"]) for i in rep["new_items"] if i["kind"] != "fleet"),
                         [("AA", 3), ("BB", 3), ("CC", 3)])
        for c in ("stuck", "cancelled", "timed out", "failure type SCRAPE_FAILED", cause.UNREAD,
                  "no exception; failed in step X"):
            self.assertFalse(cause.specific(c), c)
        self.assertTrue(cause.specific("scrapelib.HTTPError 429 www.akleg.gov"))

    def test_every_recent_fleet_cause_is_reported(self):
        """Review #464, third 1: a fleet cause whose newest day isn't the newest fleet day is still reported
        (its failures are out of the streaks, so it would vanish otherwise)."""
        older = [repo(n, failing(100 * k, 2, "ValueError: older", end="2026-12-09T05:00:00"))
                 for k, n in enumerate(["AA", "BB", "CC"], 1)]
        newer = [repo(n, failing(500 + 10 * k, 1, "KeyError: newer")) for k, n in enumerate(["DD", "EE", "FF"], 1)]
        _, rep = audit(older + newer)
        self.assertEqual(len(rep["fleet"]), 2, rep["fleet"])
        self.assertIn("failed on 2026-12-10 with the same error, `KeyError: newer`", rep["fleet"][0])
        self.assertIn("failed on 2026-12-09 with the same error, `ValueError: older`", rep["fleet"][1])
        self.assertIn("2 day(s) in a row", rep["fleet"][1])

    def test_one_cause_in_three_states_is_one_fleet_line(self):
        err = "ModuleNotFoundError: No module named 'openstates'"
        repos = [repo(n, failing(100 * k, 1, err)) for k, n in enumerate(["AA", "BB", "CC"], 1)]
        _, rep = audit(repos)
        self.assertEqual(rep["fleet"], ["3 repos in 3 states failed on 2026-12-10 with the same error, "
                                        "`ModuleNotFoundError: No module named 'openstates'` (AA, BB, CC): "
                                        "one fleet problem; 1 day(s) in a row"])
        self.assertEqual(rep["separate_failures"], [])
        self.assertEqual(rep["new_items"], [])

    def test_one_states_two_repos_are_not_a_fleet(self):
        """MO 2025 and MO 2025s1 share a cause, but they're one state's scraper."""
        repos = [repo("MO 2025", failing(1, 1, MO_XML), state="mo", session="2025"),
                 repo("MO 2025S1", failing(10, 1, MO_XML), state="mo", session="2025S1"),
                 repo("KS", failing(20, 1, MO_XML))]
        _, rep = audit(repos)
        self.assertEqual(rep["fleet"], [])
        self.assertEqual(rep["separate_failures"], [])  # 3 repos, but 2 states

    def test_state_from_before_causes_is_migrated(self):
        """Review #464, 8: verdicts saved before causes were read are "log not read" (grouped by day, not
        confirmed), and the old fleet item keeps its start under that cause, so the first audit after the
        change doesn't drop it. Unconfirmed, its failures still count in each state's streak (Tamara, 12-10), so
        the states' own items open the same day. When the next failures have their own causes, the old item
        closes and the log says why."""
        import judge as judge_mod
        repos = [repo(n, failing(100 * k, 3, "ValueError: same")) for k, n in enumerate(["AA", "BB", "CC"], 1)]
        state, _ = audit(repos)
        for runs in state["verdicts"].values():
            for v in runs.values():
                v.pop("cause")
        (old_key, old_item), = [(k, v) for k, v in state["items"].items() if k.startswith("fleet:")]
        state["items"] = {judge_mod.OLD_FLEET_KEY: dict(old_item, what="Fleet: 3 states failing on the same days")}
        for r in repos:
            r["runs"] = []
        state, rep = audit(repos, now=NOW + dt.timedelta(hours=1), state=state)
        self.assertEqual(sorted((it["name"], it["kind"], it["count"]) for it in rep["new_items"]),
                         [("AA", "failed", 3), ("BB", "failed", 3), ("CC", "failed", 3)])
        self.assertEqual(sorted(it["name"] for it in rep["open_items"]), ["AA", "BB", "CC", "Fleet"])
        new_key = judge_mod.fleet_key(cause.UNREAD)
        self.assertEqual(state["items"][new_key]["since"], old_item["since"])
        self.assertIn("a shared cause isn't confirmed", state["items"][new_key]["what"])

        own = {"AA": "ValueError: one", "BB": "KeyError: two", "CC": "OSError: three"}
        for k, r in enumerate(repos, 1):
            r["runs"] = failing(900 + k, 1, own[r["name"]], end="2026-12-13T05:00:00")
        state, rep = audit(repos, now=at("2026-12-13T20:00:00"), state=state)  # a fleet day is held 2 days
        self.assertNotIn(new_key, state["items"])
        self.assertTrue(any("is closed: it grouped failures by day before their logs were read" in line
                            for line in rep["fleet"]), rep["fleet"])
        self.assertEqual(rep["new_items"], [])  # each state's item was already open: the same item, not a new one

    def test_closed_message_only_for_the_migrated_item(self):
        """Review #464, second 4: an unread-logs fleet item of today's code closes without the migration's
        "grouped failures by day before their logs were read" message."""
        unread = {"line": None, "step": STEP, "log_error": "HTTP 500: Server Error", "retry": False}
        repos = []
        for k, n in enumerate(["AA", "BB", "CC"], 1):
            runs = failing(100 * k, 3, None)
            for r in runs:
                r["failure"] = dict(unread)
            repos.append(repo(n, runs))
        state, rep = audit(repos)
        self.assertEqual(sorted(it["kind"] for it in rep["new_items"]), ["failed", "failed", "failed", "fleet"])
        for k, r in enumerate(repos, 1):
            r["runs"] = daily(900 + 10 * k, 1, lambda _: fresh(), end="2026-12-13T05:00:00")
        state, rep = audit(repos, now=at("2026-12-13T20:00:00"), state=state)
        self.assertFalse(any(k.startswith("fleet:") for k in state["items"]))
        self.assertFalse(any("is closed" in line for line in rep["fleet"]), rep["fleet"])

    def test_unconfirmed_fleet_days_still_count_in_each_streak(self):
        """12-10, the first audit after #464: AK, NY and WI failed 12-07, 12-08 and 12-09. The 12-07/08 logs
        weren't read (verdicts from before causes), so those days were an unconfirmed 2-day grouping; 12-09 had
        each state's own cause. Each state failed 3 scheduled runs in a row, so each needs you, though the
        grouping kept them out before (Tamara: only a confirmed shared cause keeps a failure out of a streak)."""
        unread = {"line": None, "step": STEP, "log_error": None, "retry": False}
        own = {"AK 34": "scrapelib.HTTPError: 429 while retrieving https://www.akleg.gov/basis/Journal",
               "NY 2025-2026": "openstates.exceptions.CommandError: no sessions from NewYork.get_session_list()",
               "WI 2025": "scrapelib.HTTPError: 429 while retrieving https://docs.legis.wisconsin.gov/2025/x"}
        repos = []
        for k, (n, line) in enumerate(own.items(), 1):
            runs = failing(100 * k, 3, line, end="2026-12-09T18:00:00")
            for r in runs[:2]:
                r["failure"] = dict(unread, log_error="job log download: HTTP 500")
            st, sess = n.split()
            repos.append(repo(n, runs, state=st.lower(), session=sess))
        state, rep = audit(repos)
        self.assertIn("3 repos in 3 states failed on 2026-12-08 (AK 34, NY 2025-2026, WI 2025)", rep["fleet"][0])
        self.assertIn("a shared cause isn't confirmed; 2 day(s) in a row", rep["fleet"][0])
        self.assertEqual(sorted((it["name"], it["kind"], it["count"]) for it in rep["new_items"]),
                         [("AK 34", "failed", 3), ("NY 2025-2026", "failed", 3), ("WI 2025", "failed", 3)])
        self.assertFalse(any(k.startswith("fleet:") for k in state["items"]))
        # A confirmed shared cause still counts once, as the fleet's: the same 3 days with one exception.
        for r in repos:
            for run in r["runs"]:
                run["failure"] = {"line": "ModuleNotFoundError: No module named 'openstates'", "step": STEP,
                                  "log_error": None}
        state, rep = audit(repos)
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["fleet"])

    def test_a_manual_runs_before_is_the_data_repos_count(self):
        """12-10: NY 2025-2026's first good run (manual) said +10,908 (14,647 → 25,555): the summary's "before"
        counts the scraper repo's last commit, but the data repo, seeded 12-06, held 25,503. Its format run
        recorded +52."""
        def ny(data_before):
            r = run(1, "2026-12-10T03:02:00", event="workflow_dispatch", summary=fresh(before=14647, after=25555))
            if data_before is not ...:
                r["data_bills_before"] = data_before
            return [repo("NY 2025-2026", [r], state="ny", session="2025-2026", schedule="0 15 * * *")]
        import judge as judge_mod
        state, rep = audit(ny(25503))
        text = render.daily_log(rep)
        self.assertIn("NY 2025-2026 (manual) +52", text)
        self.assertNotIn("10,908", text)
        v = state["verdicts"]["org/ny-2025-2026-scraper"]["1"]
        self.assertEqual(judge_mod._bills_text(v), "updated, +52 bills (25,503 → 25,555)")
        # Not read (a scheduled run, or the read failed: named under "Couldn't read"): the summary's, as before.
        for missing in (..., None):
            _, rep = audit(ny(missing))
            self.assertIn("+10,908", render.daily_log(rep))

    def test_a_recreated_data_repo_never_reads_as_zero_before(self):
        """The fresh-repos plan (12-10): each data repo is replaced by a new one with the same name, one commit
        dated the move day. A manual run made before the move and audited after it finds no commit before it:
        that is "couldn't read", never "0 before" (the whole repo would read as new bills)."""
        import fetch

        class Api:
            def get(self, path):
                assert "/commits?until=" in path
                return []

        with self.assertRaisesRegex(ValueError, "no commit before the run, though the scraper counted 25,503 bills"):
            fetch._data_bills_before(Api(), "govbot-data/ny-2025-2026", "ny", "2025-2026", "2026-12-14T23:00:00Z",
                                     summary_before=25503)
        # A pair with nothing before (a new data repo, a scraper that counted 0): 0 is right.
        self.assertEqual(fetch._data_bills_before(Api(), "govbot-data/xx-2027", "xx", "2027", "2026-12-14T23:00:00Z",
                                                  summary_before=0), 0)

    def test_data_repo_count_reads_the_commit_before_the_run(self):
        """fetch.py counts bill folders at the data repo's last commit before a manual run; never a partial
        count, and nothing extra for a scheduled run."""
        import fetch
        import github_api
        calls = []

        class Api:
            truncated = False
            folder = "2025-2026"
            before = 14647

            def get(self, path):
                calls.append(path)
                if "/commits?until=2026-12-10T03:02:00Z" in path:
                    return [{"sha": "c0"}]
                if path.endswith("/contents/country:us/state:ny/sessions?ref=c0"):
                    return [{"type": "dir", "name": self.folder, "sha": "s1"}]
                if path.endswith("/git/trees/s1"):
                    return {"tree": [{"type": "tree", "path": "bills", "sha": "b1"}, {"type": "blob", "path": "x.json"}]}
                if path.endswith("/git/trees/b1"):
                    return {"truncated": self.truncated,
                            "tree": [{"type": "tree", "path": f"A{i}"} for i in range(3)] + [{"type": "blob", "path": "f"}]}
                if "/artifacts" in path:
                    return {"artifacts": [{"id": 9, "name": "audit-summary-ny--1", "expired": False}]}
                if path.endswith("/jobs?filter=latest&per_page=100"):
                    return {"jobs": []}
                return {"state": "active"}

            def get_pages(self, path, key, max_pages=5):
                if "openstates-scrape.yml/runs" in path:
                    return [{"id": 1, "event": self.event, "status": "completed", "conclusion": "success",
                             "created_at": "2026-12-10T03:02:00Z", "html_url": "u", "run_started_at": None}]
                return []

            def raw(self, repo, path, ref=None, max_bytes=None):
                raise github_api.ApiError(404, "Not Found")

            def artifact_file(self, repo, artifact_id, name):
                return json.dumps(fresh(before=self.before, after=25555))

        ny = repo("NY 2025-2026", [], state="ny", session="2025-2026")
        api = Api()
        api.event = "workflow_dispatch"
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertEqual(r["runs"][0]["data_bills_before"], 3)
        api.truncated = True
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertIsNone(r["runs"][0]["data_bills_before"])
        self.assertIn("data repo bill count before run 1: the bills listing is truncated", r["errors"])
        # Review (12-10), 3: a folder spelled differently from jurisdictions.yml isn't "0 bills before" while the
        # scraper counted some: named, and the summary's count stays (never "+25,555 (0 → 25,555)").
        api.truncated, api.folder = False, "20252026"
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertIsNone(r["runs"][0]["data_bills_before"])
        self.assertIn("data repo bill count before run 1: no country:us/state:ny/sessions/2025-2026 at c0, though "
                      "the scraper counted 14,647 bills before", r["errors"])
        _, rep = audit([dict(ny, runs=[dict(r["runs"][0], summary=fresh(before=14647, after=25555))])])
        self.assertIn("NY 2025-2026 (manual) +10,908", render.daily_log(rep))
        # A fresh pair (nothing before by either count) is 0, with nothing to name.
        api.before = 0
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertEqual(r["runs"][0]["data_bills_before"], 0)
        self.assertEqual([e for e in r["errors"] if "data repo" in e], [])
        api.folder, api.before = "2025-2026", 14647
        calls.clear()
        api.event = "schedule"
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertNotIn("data_bills_before", r["runs"][0])
        self.assertFalse(any("/commits?" in c for c in calls))

    def test_failed_data_repo_count_is_read_again(self):
        """Review #472, 1: a call that failed (5xx) marks the run fetch_failed, so its "before" isn't the
        scraper's +10,908 for good: the verdict isn't final, and the next audit reads the count again."""
        import fetch
        import github_api

        class Api:
            down = True

            def get(self, path):
                if "/commits?until=" in path:
                    if self.down:
                        raise github_api.ApiError(502, "Bad Gateway")
                    return [{"sha": "c0"}]
                if path.endswith("/contents/country:us/state:ny/sessions?ref=c0"):
                    return [{"type": "dir", "name": "2025-2026", "sha": "s1"}]
                if path.endswith("/git/trees/s1"):
                    return {"tree": [{"type": "tree", "path": "bills", "sha": "b1"}]}
                if path.endswith("/git/trees/b1"):
                    return {"truncated": False, "tree": [{"type": "tree", "path": "A"}]}
                if "/artifacts" in path:
                    return {"artifacts": [{"id": 9, "name": "audit-summary-ny--1", "expired": False}]}
                if path.endswith("/jobs?filter=latest&per_page=100"):
                    return {"jobs": []}
                return {"state": "active"}

            def get_pages(self, path, key, max_pages=5):
                if "openstates-scrape.yml/runs" in path:
                    return [{"id": 1, "event": "workflow_dispatch", "status": "completed", "conclusion": "success",
                             "created_at": "2026-12-10T03:02:00Z", "html_url": "u", "run_started_at": None}]
                return []

            def raw(self, repo, path, ref=None, max_bytes=None):
                raise github_api.ApiError(404, "Not Found")

            def artifact_file(self, repo, artifact_id, name):
                return json.dumps(fresh(before=14647, after=25555))

        ny = repo("NY 2025-2026", [], state="ny", session="2025-2026")
        api = Api()
        r = fetch.fetch_repo(api, ny, NOW, "2026-12-09T00:00:00Z", set())
        self.assertTrue(r["runs"][0]["fetch_failed"])
        state, rep = audit([r])
        self.assertEqual(state["verdicts"]["org/ny-2025-2026-scraper"], {})  # not saved as final
        api.down = False  # the next audit: the run isn't known, so it is read again
        r = fetch.fetch_repo(api, ny, NOW + dt.timedelta(days=1), "2026-12-09T00:00:00Z", set())
        self.assertEqual(r["runs"][0]["data_bills_before"], 1)
        self.assertNotIn("fetch_failed", r["runs"][0])
        state, rep = audit([r], now=NOW + dt.timedelta(days=1), state=state)
        self.assertTrue(state["verdicts"]["org/ny-2025-2026-scraper"]["1"]["final"])
        # Kept for good only after RETRY_HOURS: then the scraper's count stands.
        api.down = True
        r = fetch.fetch_repo(api, ny, NOW + dt.timedelta(days=3), "2026-12-09T00:00:00Z", set())
        state, _ = audit([r], now=NOW + dt.timedelta(days=3))
        self.assertTrue(state["verdicts"]["org/ny-2025-2026-scraper"]["1"]["final"])

    def test_unread_logs_are_never_a_confirmed_cause(self):
        """Review #464, 1: a log that couldn't be read (the step still known) is "log not read", so three
        states are not one confirmed fleet problem."""
        unread = {"line": None, "step": STEP, "log_error": "HTTP 403: Resource not accessible by integration"}
        self.assertEqual(cause.cause_key(unread), "log not read")
        repos = []
        for k, n in enumerate(["AA", "BB", "CC"], 1):
            runs = failing(100 * k, 1, None)
            runs[0]["failure"] = dict(unread)
            repos.append(repo(n, runs))
        _, rep = audit(repos)
        self.assertEqual(len(rep["fleet"]), 1)
        self.assertIn("a shared cause isn't confirmed", rep["fleet"][0])
        self.assertNotIn("same error", rep["fleet"][0])

    def test_an_unread_log_is_read_again(self):
        """Review #464, first 7 and second 1: a failure whose log couldn't be read is final at once (it counts
        in the streak and is shown once), but is fetched again until RETRY_HOURS, refreshing only its cause.
        A log that's gone (404, 410) or refused (401, 403) isn't read again."""
        import judge as judge_mod
        timeout = {"line": None, "step": STEP, "log_error": "job log download: timed out", "retry": True}

        def first(failure, now):
            runs = failing(1, 1, None)
            runs[0]["failure"] = dict(failure)
            state, rep = audit([repo("XX", runs)], now=now)
            return state, rep, state["verdicts"]["org/xx-scraper"]["1"]
        soon, late = NOW, at("2026-12-10T05:00:00") + dt.timedelta(hours=judge_mod.RETRY_HOURS + 2)
        state, rep, v = first(timeout, soon)
        self.assertTrue(v["final"])
        self.assertEqual(v["cause"], cause.UNREAD)
        self.assertEqual(judge_mod.known_ids(state, soon), {"org/xx-scraper": []})  # fetched again
        self.assertEqual(judge_mod.known_ids(state, late), {"org/xx-scraper": [1]})
        self.assertNotIn("log_retry_until", first(timeout, late)[2])
        gone = {"line": None, "step": STEP, "log_error": "HTTP 410: Gone", "retry": False}
        self.assertNotIn("log_retry_until", first(gone, soon)[2])

        # The next audit reads it: the cause is refreshed, and the run isn't shown a second time.
        runs = failing(1, 1, "ValueError: found it")
        state, rep = audit([repo("XX", runs)], now=soon + dt.timedelta(hours=1), state=state)
        v = state["verdicts"]["org/xx-scraper"]["1"]
        self.assertEqual(v["cause"], "ValueError: found it")
        self.assertIn("`ValueError: found it`", v["reason"])
        self.assertNotIn("log_retry_until", v)
        self.assertEqual(rep["runs"], [])

        # Three days of unread logs: a "needs you" item at once, not 2 days later.
        runs = failing(1, 3, None)
        for r in runs:
            r["failure"] = dict(timeout)
        _, rep = audit([repo("XX", runs)])
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["failed"])

        import fetch
        import github_api

        class Api:
            def __init__(self, err):
                self.err = err

            def job_log(self, repo, job_id):
                raise self.err
        rec = {"failed_job_id": 7, "failed_step": STEP, "failed_window": ("2026-12-10T04:00:10", "2026-12-10T04:30:00")}
        retry = lambda err, r=rec: fetch._failure(Api(err), "o/r", dict(r))["retry"]  # noqa: E731
        self.assertTrue(retry(github_api.ApiError(0, "job log download: timed out")))
        self.assertTrue(retry(github_api.ApiError(403, "API rate limit exceeded for installation")))
        self.assertFalse(retry(github_api.ApiError(403, "Resource not accessible by integration")))
        self.assertFalse(retry(github_api.ApiError(410, "Gone")))
        self.assertTrue(retry(None, {"jobs_failed": True}))
        self.assertFalse(retry(None, {}))

    def test_no_failed_step_means_the_log_isnt_searched(self):
        """Review #464, third 2: a failed job with no failed step (the runner lost contact) isn't searched
        as a whole log, where a caught traceback could be named; it says so."""
        import fetch

        class Api:
            def job_log(self, repo, job_id):
                raise AssertionError("the log must not be read")
        failure = fetch._failure(Api(), "o/r", {"failed_job_id": 7, "failed_step": None, "failed_window": None})
        self.assertEqual(failure, {"line": None, "step": None, "log_error": None, "retry": False, "no_failed_step": True})
        self.assertEqual(cause.cause_key(failure), cause.NO_FAILED_STEP)
        self.assertFalse(cause.specific(cause.NO_FAILED_STEP))
        no_times = fetch._failure(Api(), "o/r", {"failed_job_id": 7, "failed_step": STEP, "failed_window": None})
        self.assertEqual(cause.cause_key(no_times), cause.UNREAD)
        runs = failing(1, 1, None)
        runs[0]["failure"] = failure
        _, rep = audit([repo("XX", runs)])
        self.assertIn("no step of its failed job concluded \"failure\"", rep["runs"][0]["lines"][0])
        repos = [repo(n, failing(100 * k, 1, None)) for k, n in enumerate(["AA", "BB", "CC"], 1)]
        for r in repos:
            r["runs"][0]["failure"] = dict(failure)
        _, rep = audit(repos)
        self.assertIn("the same way, failed jobs with no failed step", rep["fleet"][0])
        self.assertNotIn("same error", rep["fleet"][0])

    def test_a_run_with_no_failed_job_says_so(self):
        """Review #464, second 8: a failed run whose job was cancelled (timeout-minutes) has no log to read;
        that isn't "log not read"."""
        import fetch
        failure = fetch._failure(None, "o/r", {})
        self.assertEqual(failure, {"line": None, "step": None, "log_error": None, "retry": False, "no_failed_job": True})
        self.assertEqual(cause.cause_key(failure), cause.NO_FAILED_JOB)
        self.assertFalse(cause.specific(cause.NO_FAILED_JOB))
        runs = failing(1, 1, None)
        runs[0]["failure"] = failure
        _, rep = audit([repo("XX", runs)])
        shown = rep["runs"][0]["lines"][0]
        self.assertIn('none of its jobs concluded "failure"', shown)
        self.assertNotIn("log not read", shown)

    def test_unreadable_log_says_so(self):
        runs = failing(1, 1, None)
        runs[0]["failure"] = {"line": None, "step": STEP, "log_error": "HTTP 410: Gone"}
        _, rep = audit([repo("XX", runs)])
        self.assertIn("failed before recording a result (log not read: HTTP 410: Gone)", rep["runs"][0]["lines"][0])


# ------------------------------------------------------------------ a fixed audit time (Tamara, 12-10)

class FixedTime(unittest.TestCase):
    """Ida's cron starts the audit at a fixed time; GitHub's schedule is a backup that may start hours late."""

    def test_each_run_belongs_to_the_day_of_the_newest_audit_time(self):
        import auditor
        day = lambda now: auditor.audit_day(at(now), "23:37")
        self.assertEqual(day("2026-12-13T23:37:20"), "2026-12-13")  # Ida's run, on time
        self.assertEqual(day("2026-12-13T23:25:00"), "2026-12-13")  # a little early still counts
        self.assertEqual(day("2026-12-13T23:15:00"), "2026-12-12")
        self.assertEqual(day("2026-12-14T10:02:00"), "2026-12-13")  # the backup, next morning: Sunday's audit
        self.assertEqual(auditor.audit_day(at("2026-12-14T10:02:00")), "2026-12-14")  # no fixed time: today
        self.assertEqual(auditor.audit_day(at("2026-12-14T00:01:00"), "00:05"), "2026-12-14")

    def test_ida_and_the_backup_skip_a_day_already_posted_and_by_hand_never(self):
        import auditor, os, tempfile
        done = {"audit_day": "2026-12-13", "last_run": "2026-12-13T23:37:41Z"}
        self.assertTrue(auditor.already_done(done, "2026-12-13", "backup"))
        self.assertTrue(auditor.already_done(done, "2026-12-13", "ida"))  # Ida late, after the backup
        self.assertFalse(auditor.already_done(done, "2026-12-13", "hand"))
        self.assertFalse(auditor.already_done(done, "2026-12-14", "backup"))
        self.assertFalse(auditor.already_done(None, "2026-12-13", "backup"))
        # The skip happens before anything is read or posted: no token, no network, no output, state untouched.
        with tempfile.TemporaryDirectory() as d:
            state = Path(d) / "state.json"
            state.write_text(json.dumps(done))
            env = {k: os.environ.pop(k) for k in ("GITHUB_TOKEN", "GH_TOKEN", "GITHUB_STEP_SUMMARY") if k in os.environ}
            try:
                code = auditor.main(["run", "--settings", str(Path(d) / "none.yml"), "--state", str(state),
                                     "--out", str(Path(d) / "out"), "--now", "2026-12-14T10:02:00Z",
                                     "--audit-time", "23:37", "--started-by", "backup", "--post", "--repo", "o/r"])
            finally:
                os.environ.update(env)
            self.assertEqual(code, 0)
            self.assertFalse((Path(d) / "out").exists())
            self.assertEqual(json.loads(state.read_text()), done)

    def test_the_backup_says_whether_ida_started_the_audit(self):
        import auditor
        from github_api import ApiError

        class Api:
            def __init__(self, runs=None, error=None): self.runs, self.error, self.paths = runs, error, []
            def get(self, path):
                self.paths.append(path)
                if self.error:
                    raise self.error
                return {"workflow_runs": self.runs}

        now = at("2026-12-14T10:02:00")
        none = auditor.backup_note(Api([]), "o/r", now, "23:37")
        self.assertIn("GitHub's backup schedule at 12-14 10:02 UTC, as no audit had posted for 2026-12-13", none)
        self.assertIn("Ida didn't start it at 23:37 UTC", none)
        failed = {"created_at": "2026-12-13T23:37:05Z", "status": "completed", "conclusion": "failure",
                  "html_url": "https://example/run/9"}
        older = dict(failed, created_at="2026-12-13T09:00:00Z", conclusion="success")  # before the audit time
        one = auditor.backup_note(Api([older, failed]), "o/r", now, "23:37")
        self.assertIn("Started by Ida or by hand since 23:37 UTC, none posted: 23:37 UTC, failure (https://example/run/9).", one)
        self.assertNotIn("09:00", one)
        self.assertNotIn("didn't start", one)
        cut = auditor.backup_note(Api(error=ApiError(403, "Resource not accessible by integration")), "o/r", now, "23:37")
        self.assertIn("Couldn't check whether Ida started it at 23:37 UTC (HTTP 403", cut)

    def test_a_backup_on_monday_morning_is_sundays_audit_with_its_weekly(self):
        import auditor
        facts = {"now": "2026-12-14T10:02:00Z", "jurisdictions_error": None,
                 "repos": [repo("OH", daily(10, 3, lambda k: fresh(), end="2026-12-13T05:00:00"))]}
        now = at("2026-12-14T10:02:00")
        state, rep, texts = auditor.outputs(facts, SETTINGS, [], None, now, day="2026-12-13", note="**Started by:** X")
        self.assertTrue(texts["daily-log.md"].startswith("### Daily log, 2026-12-13 (audit run 12-14 10:02 UTC)\n\n"
                                                         "**Auditor:** ran 10:02 UTC"))
        self.assertIn("\n**Started by:** X\n", texts["daily-log.md"])
        self.assertTrue(texts["weekly.md"].startswith("### Weekly summary, 2026-12-13"))
        self.assertEqual((state["audit_day"], state["weekly_for"]), ("2026-12-13", "2026-12-13"))
        # The same Sunday again (a run by hand): no second weekly. Monday's own audit: none either.
        _, _, again = auditor.outputs(facts, SETTINGS, [], state, now + dt.timedelta(hours=2), day="2026-12-13")
        self.assertIsNone(again["weekly.md"])
        monday, _, texts = auditor.outputs(facts, SETTINGS, [], state, at("2026-12-14T23:37:30"), day="2026-12-14")
        self.assertIsNone(texts["weekly.md"])
        self.assertTrue(texts["daily-log.md"].startswith("### Daily log, 2026-12-14 (23:37 UTC)"))
        self.assertEqual(monday["weekly_for"], "2026-12-13")
        # Without a fixed time (the workflow before the switch), no audit day is recorded, so Ida's first start
        # that evening isn't skipped as "already posted".
        before, _, _ = auditor.outputs(facts, SETTINGS, [], None, now)
        self.assertNotIn("audit_day", before)

    def test_two_backup_days_in_a_row_need_you_and_idas_start_clears_it(self):
        """Review fixed-time, 2: an expired token stops Ida's starts; the daily log alone says so quietly."""
        import auditor
        facts = lambda now: {"now": iso(now), "jurisdictions_error": None,
                             "repos": [repo("OH", daily(10, 3, lambda k: fresh(), end=iso(now - dt.timedelta(hours=6))[:-1]))]}
        run_ = lambda state, now, day, by: auditor.outputs(facts(now), SETTINGS, [], state, now, day=day,
                                                           started_by=by, audit_repo="govbot-data/auditor")
        s1, r1, t1 = run_(None, at("2026-12-15T10:00:00"), "2026-12-14", "backup")
        self.assertEqual((r1["new_items"], t1["needs-you.md"]), ([], None))  # one backup day: the daily log only
        s2, r2, t2 = run_(s1, at("2026-12-16T09:00:00"), "2026-12-15", "backup")
        self.assertEqual([it["what"] for it in r2["new_items"]],
                         ["The audit wasn't posted at its fixed time for 2 days in a row (since 2026-12-14); "
                          "GitHub's backup schedule posted it, hours late"])
        self.assertIn("journalctl --user -u govbot-auditor-start", t2["needs-you.md"])
        self.assertIn("https://github.com/govbot-data/auditor/actions/workflows/state-auditor.yml", t2["needs-you.md"])
        s3, r3, _ = run_(s2, at("2026-12-16T12:00:00"), "2026-12-15", "hand")  # by hand: still open
        self.assertIn("ida:clock", s3["items"])
        s4, r4, t4 = run_(s3, at("2026-12-16T23:37:30"), "2026-12-16", "ida")
        self.assertNotIn("ida:clock", s4["items"])
        self.assertNotIn("backup_days", s4)
        self.assertIn("**Cleared:** The audit wasn't posted at its fixed time", t4["daily-log.md"])
        # The fixed time turned off (no started_by): the count goes, so the item can't stay open for ever.
        s5, _, _ = run_(s3, at("2026-12-16T20:07:00"), None, None)
        self.assertNotIn("ida:clock", s5["items"])
        self.assertNotIn("backup_days", s5)

    def test_the_format_window_starts_at_the_last_audit(self):
        """Review fixed-time, 1: Ida posted 12-13 at 23:37, missed 12-14, and the backup ran 12-15 10:00.
        A format run at 12-14 05:00 was in neither audit's last 24 h."""
        r = repo("OH", daily(10, 3, lambda k: fresh(), end="2026-12-14T04:00:00"),
                 format_runs=[{"created_at": "2026-12-14T05:00:00Z", "status": "completed", "conclusion": "success"}])
        state = {"last_run": "2026-12-13T23:37:40Z"}
        _, rep = audit([r], now=at("2026-12-15T10:00:00"), state=state)
        self.assertEqual((rep["format_ran"], rep["format_not_run"]), (["OH"], []))
        # An audit rerun an hour after the last still looks back 24 h.
        _, rep = audit([copy.deepcopy(r)], now=at("2026-12-14T23:00:00"), state={"last_run": "2026-12-14T22:00:00Z"})
        self.assertEqual(rep["format_ran"], ["OH"])


    def test_new_bills_dont_change_which_day_the_weekly_is_for(self):
        """#474's CI: the new-bills loop's `day` overwrote the audit day, so a Sunday with new bills posted no
        weekly, and a Thursday whose newest bills were from a Sunday posted one."""
        def oh(seen):
            return repo("OH", daily(10, 3, lambda k: fresh(), end="2026-12-13T05:00:00"), new_bills_seen=seen)
        _, rep = audit([oh({"2026-12-12": 5})], now=at("2026-12-13T23:37:30"))  # Sunday; new bills on Saturday
        self.assertEqual([nb[:3] for nb in rep["new_bills"]], [("OH", "2026-12-12", 5)])
        self.assertIsNotNone(rep["weekly"])
        _, rep = audit([oh({"2026-12-13": 5})], now=at("2026-12-17T23:37:30"))  # Thursday; new bills on Sunday
        self.assertIsNone(rep["weekly"])

    def test_the_weekly_covers_the_time_since_the_last_weekly(self):
        """Review fixed-time, 4: last week's weekly was posted by a late backup (Mon 10:00), this one by Ida
        (Sun 23:37), under 7 days later. An item cleared by that backup audit was listed then, not again."""
        def cleared(what, at_):
            return {"repo": None, "name": "x", "kind": "x", "what": what, "since": "2026-12-01T00:00:00Z",
                    "opened_at": "2026-12-01T00:00:00Z", "last_seen": at_, "cleared_at": at_, "cleared_after_run": at_,
                    "check": "x"}
        state = {"last_run": "2026-12-19T23:37:00Z", "weekly_for": "2026-12-13", "weekly_at": "2026-12-14T10:00:00Z",
                 "cleared": {"a": cleared("listed last week", "2026-12-14T10:00:00Z"),
                             "b": cleared("cleared on Tuesday", "2026-12-15T23:37:00Z")}}
        new, rep = audit([repo("OH", daily(10, 3, lambda k: fresh(), end="2026-12-20T05:00:00"))],
                         now=at("2026-12-20T23:37:30"), state=state)
        self.assertEqual([c["what"] for c in rep["weekly"]["cleared"]], ["cleared on Tuesday"])
        self.assertEqual(new["weekly_at"], "2026-12-20T23:37:30Z")
        # No weekly before (the first after the switch): the last 7 days, as before.
        _, rep = audit([repo("OH", daily(10, 3, lambda k: fresh(), end="2026-12-20T05:00:00"))],
                       now=at("2026-12-20T23:37:30"), state=dict(state, weekly_at=None))
        self.assertEqual(sorted(c["what"] for c in rep["weekly"]["cleared"]), ["cleared on Tuesday", "listed last week"])


class Renames(unittest.TestCase):
    """12-12: the 9 `<st>-legislation` scrapers are renamed on GitHub to `<st>-<session>-scraper` (the same repo,
    the same runs), and jurisdictions.yml then lists the new name. GU, PA and VI have open problems."""

    def day1(self):
        gu = repo("GU", daily(1, 3, lambda k: fallback("S6_VALIDATION")), new_bills_seen={"2026-12-09": 4})
        return audit([gu, repo("OH", daily(10, 3, lambda k: fresh()))])

    def day2(self, s1, renamed=None, rename_errors=None):
        runs = daily(1, 3, lambda k: fallback("S6_VALIDATION")) + \
            daily(4, 1, lambda k: fallback("S6_VALIDATION"), end="2026-12-11T05:00:00")
        for r in runs[:3]:
            r["known"] = True
        gu = repo("GU 38th", runs, session="38th", state="gu", new_bills_seen={"2026-12-09": 4})
        facts = {"now": iso(NOW + dt.timedelta(hours=24)), "jurisdictions_error": None,
                 "repos": [gu, repo("OH", daily(10, 3, lambda k: fresh()))],
                 "renamed": renamed or {}, "rename_errors": rename_errors or {}}
        return judge(facts, SETTINGS, s1, NOW + dt.timedelta(hours=24))

    def test_a_renamed_scraper_keeps_its_open_problem_and_runs(self):
        s1, _ = self.day1()
        opened_at = s1["items"]["stale:org/gu-scraper"]["opened_at"]
        s2, rep = self.day2(s1, renamed={"org/gu-scraper": "org/gu-38th-scraper"})
        it = s2["items"]["stale:org/gu-38th-scraper"]
        self.assertEqual((it["opened_at"], it["count"], it["repo"]), (opened_at, 4, "org/gu-38th-scraper"))
        self.assertTrue(it["what"].startswith("GU 38th: "))
        self.assertNotIn("stale:org/gu-scraper", s2["items"])
        self.assertEqual((rep["new_items"], rep["closed_items"], rep["back_items"]), ([], [], []))
        self.assertEqual((rep["list_added"], rep["list_removed"], rep["renamed"]), ([], [], [("GU", "GU 38th")]))
        self.assertEqual(rep["new_bills"], [])  # 12-09's 4 were reported under the old name
        self.assertEqual(sorted(s2["verdicts"]["org/gu-38th-scraper"]), ["1", "2", "3", "4"])
        self.assertNotIn("org/gu-scraper", s2["verdicts"])
        log = render.daily_log(rep)
        self.assertIn("**Renamed on GitHub (the same scraper repo):** GU → GU 38th.", log)
        self.assertNotIn("Closed, not fixed", log)

    def test_without_the_rename_the_problem_closes_and_opens_as_new(self):
        """What the check prevents: the open problem closed as "no longer checked", then the same problem new."""
        s1, _ = self.day1()
        _, rep = self.day2(s1)
        self.assertEqual([it["name"] for it in rep["closed_items"]], ["GU"])
        self.assertEqual([it["name"] for it in rep["new_items"]], ["GU 38th"])
        self.assertEqual(rep["list_removed"], ["GU"])

    def test_a_rename_that_couldnt_be_read_leaves_the_problem_open(self):
        s1, _ = self.day1()
        s2, rep = self.day2(s1, rename_errors={"org/gu-scraper": "HTTP 502: Bad Gateway"})
        self.assertIn("stale:org/gu-scraper", s2["items"])
        self.assertEqual(rep["closed_items"], [])
        self.assertIn("GU: whether it was renamed: HTTP 502: Bad Gateway", rep["unreadable"])
        self.assertIn("org/gu-scraper", s2["new_bills_reported"])
        self.assertIn("org/gu-scraper", judge_previous(s2))  # asked again at the next audit

    def test_a_failed_check_is_asked_again_for_a_repo_with_no_item(self):
        """Review #492, 1: OH has no open item, so only the saved list remembers its old name. A 502 must not
        drop it: the next audit asks again, and finds the rename instead of reading OH 2026 as a new repo."""
        s1, _ = self.day1()
        oh_runs = daily(10, 3, lambda k: fresh())
        for r in oh_runs:
            r["known"] = True
        oh = repo("OH 2026", oh_runs, session="2026", state="oh")
        facts = {"now": iso(NOW + dt.timedelta(hours=24)), "jurisdictions_error": None, "repos": [oh],
                 "renamed": {}, "rename_errors": {"org/oh-scraper": "HTTP 502: Bad Gateway"}}
        s2, rep = judge(facts, SETTINGS, s1, NOW + dt.timedelta(hours=24))
        self.assertIn("org/oh-scraper", s2["repos"])
        self.assertIn("org/oh-scraper", judge_previous(s2))
        self.assertNotIn("OH", rep["list_removed"])
        facts2 = dict(facts, now=iso(NOW + dt.timedelta(hours=48)), renamed={"org/oh-scraper": "org/oh-2026-scraper"},
                      rename_errors={})
        s3, rep3 = judge(facts2, SETTINGS, s2, NOW + dt.timedelta(hours=48))
        self.assertEqual(rep3["renamed"], [("OH", "OH 2026")])
        self.assertNotIn("org/oh-scraper", s3["repos"])
        self.assertEqual(rep3["list_removed"], [])

    def test_find_renames_asks_github(self):
        import fetch
        from github_api import ApiError

        class Api:
            def get(self, path):
                return {"repos/org/gu-scraper": {"full_name": "org/GU-38th-scraper"},
                        "repos/org/vi-scraper": {"full_name": "org/vi-scraper"}}.get(path) or self.fail(path)

            def fail(self, path):
                raise ApiError(404 if "az" in path else 502, "x")

        renamed, errors = fetch.find_renames(
            Api(), ["org/gu-scraper", "org/vi-scraper", "org/az-scraper", "org/pa-scraper", "org/oh-scraper"],
            ["org/gu-38th-scraper", "org/oh-scraper"])
        self.assertEqual(renamed, {"org/gu-scraper": "org/gu-38th-scraper"})  # vi: not renamed; az: gone
        self.assertEqual(list(errors), ["org/pa-scraper"])


class EmptyScrape(unittest.TestCase):
    """12-12, CA 20252026: every run since 12-08 was green, read as a fresh scrape with failure_type NONE, and
    saved 0 bills (os-update had failed: "no objects returned from CABillScraper")."""

    def test_a_fresh_scrape_with_no_bills_is_not_an_update(self):
        _, rep = audit([repo("CA 20252026", daily(1, 3, lambda k: fresh(0, 0)), session="20252026")])
        self.assertEqual([it["name"] for it in rep["new_items"]], ["CA 20252026"])
        self.assertIn("the scrape saved no bills", rep["new_items"][0]["what"])
        _, rep = audit([repo("NY 2025-2026", daily(1, 3, lambda k: fresh(25555, 25555, bills=0)), session="2025-2026")])
        self.assertEqual(rep["new_items"], [])  # `bills` 0 with bills saved is an ordinary day

    def test_saved_empty_scrapes_count_at_once(self):
        """The 3 runs saved as "updated" before this count, so CA opens at the next audit, not 3 runs later."""
        runs = daily(1, 3, lambda k: fresh(0, 0), end="2026-12-09T05:00:00")
        s1, _ = audit([repo("CA 20252026", runs, session="20252026")], now=NOW - dt.timedelta(days=1))
        for v in s1["verdicts"]["org/ca-20252026-scraper"].values():
            v["result"], v["reason"] = "updated", ""  # as main saved them before
        for k in list(s1["items"]):
            del s1["items"][k]
        later = daily(4, 1, lambda k: fresh(0, 0))
        for r in runs:
            r["known"] = True
        _, rep = audit([repo("CA 20252026", runs + later, session="20252026")], state=s1)
        self.assertEqual([(it["name"], it["count"]) for it in rep["new_items"]], [("CA 20252026", 4)])


def judge_previous(state):
    from judge import previous_repos
    return previous_repos(state)


class PatchedScrapers(unittest.TestCase):
    """The weekly "Patched scrapers" section and its Needs-you items (briefs/patched-scrapers.md; Tamara 12-30)."""
    SUN = at("2026-12-13T20:00:00")
    BASE, FIX, MERGE, HEAD = "ca6b4f69b" + "0" * 31, "effc29091" + "0" * 31, "b42355cc6" + "0" * 31, "eb7fcdccb" + "0" * 31

    def entry(self, stage="running-patched", since="2026-12-11", **kw):
        p = {"stage": stage, "fixes": "reads the API", "fork_branch": "tamara-builds/openstates-scrapers:ma-api-scraper",
             "fix_commit": self.FIX, "base_upstream": self.BASE, "since": since,
             "our_issue": "openstates/issues#1469", "our_pr": "openstates/openstates-scrapers#6138"}
        p.update(kw)
        return {k: v for k, v in p.items() if v is not None}

    def facts(self, pr="open", in_latest=False, changed=False, provenance=True, errors=None):
        merged = pr == "merged"
        return {"pr": {"state": "open" if pr == "open" else "closed", "merged": merged,
                       "merged_at": "2026-12-12T10:00:00Z" if merged else None,
                       "closed_at": None if pr == "open" else "2026-12-12T10:00:00Z",
                       "merge_commit_sha": self.MERGE, "html_url": "https://example/pr/6138"},
                "latest": {"built_sha": self.HEAD, "built_at": "2026-12-12T11:00:00Z", "contains_fix": in_latest}
                if merged else None,
                "files": ["scrapers/ma/bills.py"],
                "upstream": None if merged else {"scrapers/ma/bills.py": {
                    "changed": changed, "sha": "36ee99876", "date": "2026-12-12T08:00:00Z", "html_url": "https://example/c"}},
                "provenance": provenance, "errors": errors or {}}

    def ma(self, patch, facts=None, runs=None, schedule="0 4 * * *", end="2026-12-13T05:00:00", days=3):
        runs = daily(1, days, lambda k: fresh(), end=end) if runs is None else runs
        return repo("MA 194th", runs, runner="self-hosted", schedule=schedule, session="194th", state="ma",
                    patch=patch, patch_facts=facts, local_reason=None)

    def kinds(self, rep, key="new_items"):
        return sorted(it["kind"] for it in rep[key] if it["kind"].startswith("patch_"))

    CHECKED = {"checked": "2026-12-13", "checked_notes": "claude-chats/patched-scrapers/ma-checked.md"}

    def test_a_checked_entry_is_ready_for_upstream(self):
        # Tamara, 01-01: "checked" replaced 3 clean days. It's judged by hand and recorded in the entry.
        _, rep = audit([self.ma(self.entry(since="2026-12-12", checked_commit=self.FIX, **self.CHECKED), self.facts())],
                       now=self.SUN)
        self.assertEqual(self.kinds(rep), ["patch_upstream"])
        it = rep["new_items"][0]
        self.assertEqual(it["what"], "MA 194th: ready for upstream: checked 2026-12-13 on our fix effc29091 "
                                     "(notes: govbot-notes: claude-chats/patched-scrapers/ma-checked.md)")
        self.assertEqual(it["since"], "2026-12-13T00:00:00Z")
        self.assertEqual(it["evidence"], f"https://github.com/tamara-builds/openstates-scrapers/commit/{self.FIX}")
        self.assertTrue(it["check"].startswith("open our own issue (tamara-builds)"))
        self.assertIn("running-patched, day 1 (since 2026-12-12); checked 2026-12-13 on effc29091 "
                      "(govbot-notes: claude-chats/patched-scrapers/ma-checked.md);", render.weekly(rep))
        # An abbreviated checked_commit is the same commit; a URL for the notes is the evidence
        notes = "https://github.com/x/y/blob/main/n.md"
        _, rep = audit([self.ma(self.entry(checked_commit=self.FIX[:9], **{**self.CHECKED, "checked_notes": notes}),
                                self.facts())], now=self.SUN)
        self.assertEqual([i["evidence"] for i in rep["new_items"]], [notes])

    def test_runs_alone_are_never_ready(self):
        # Clean scheduled runs no longer count towards anything: only the record does.
        _, rep = audit([self.ma(self.entry(since="2026-12-01"), self.facts(), days=10)], now=self.SUN)
        self.assertEqual(self.kinds(rep), [])
        self.assertIn("not checked yet (recorded by hand: `checked`, `checked_commit`, `checked_notes`)",
                      render.weekly(rep))

    def test_a_check_on_other_fix_code_isnt_ready(self):
        # The check follows the fix's code: fix_commit moved on (the fix changed, or a rebase whose record wasn't moved)
        state, rep = audit([self.ma(self.entry(checked_commit=self.FIX, **self.CHECKED), self.facts())], now=self.SUN)
        self.assertEqual(self.kinds(rep), ["patch_upstream"])
        _, rep = audit([self.ma(self.entry(fix_commit=self.HEAD, checked_commit=self.FIX, **self.CHECKED), self.facts())],
                       now=self.SUN + dt.timedelta(days=1), state=state)
        self.assertEqual(self.kinds(rep), [])
        self.assertEqual([c["kind"] for c in rep["cleared_today"]], ["patch_upstream"])
        self.assertIn("MA 194th: checked 2026-12-13 on effc29091, but fix_commit is now eb7fcdccb: not ready for "
                      "upstream until it's checked again", render.daily_log(rep))  # the reason, the day it clears
        _, rep = audit([self.ma(self.entry(fix_commit=self.HEAD, checked_commit=self.FIX, **self.CHECKED), self.facts())],
                       now=self.SUN)  # the weekly section is Sunday's
        self.assertIn("⚠️ checked 2026-12-13 on effc29091, but the fix is now eb7fcdccb: check it again, or move "
                      "`checked_commit` if the fix's code is the same", render.weekly(rep))

    def test_the_check_is_shown_when_the_run_history_wasnt_read(self):
        r = self.ma(self.entry(checked_commit=self.FIX, **self.CHECKED), self.facts())
        r["errors"] = ["run history: 502"]
        state, rep = audit([r], now=self.SUN)
        self.assertIn("checked 2026-12-13 on effc29091", render.weekly(rep))
        self.assertEqual(self.kinds(rep), ["patch_upstream"])  # judged from the entry alone: opens that day
        r = self.ma(self.entry(fix_commit=self.HEAD, checked_commit=self.FIX, **self.CHECKED), self.facts())
        r["errors"] = ["run history: 502"]
        _, rep = audit([r], now=self.SUN + dt.timedelta(days=1), state=state)
        self.assertEqual([c["kind"] for c in rep["cleared_today"]], ["patch_upstream"])  # and clears, not carried over

    def test_each_action_is_one_item(self):
        cases = [(self.facts(pr="closed"), ["patch_pr_closed"]),
                 (self.facts(pr="merged", in_latest=True), ["patch_back"]),
                 (self.facts(pr="merged", in_latest=False), []),
                 (self.facts(changed=True), ["patch_rebase"]),
                 (self.facts(provenance=False), ["patch_provenance"]),
                 (self.facts(), [])]
        for facts, want in cases:
            _, rep = audit([self.ma(self.entry("watching"), facts)], now=self.SUN)
            self.assertEqual(self.kinds(rep), want, facts)
        _, rep = audit([self.ma(self.entry("watching"), self.facts(pr="merged", in_latest=True))], now=self.SUN)
        self.assertIn("ready to go back: openstates/openstates-scrapers#6138 merged 2026-12-12 and in "
                      "openstates/scrapers:latest (built 2026-12-12)", rep["new_items"][0]["what"])

    def test_an_item_stays_until_the_stage_moves_and_comes_back_as_back(self):
        state, rep = audit([self.ma(self.entry("watching"), self.facts(changed=True))], now=self.SUN)
        self.assertEqual(self.kinds(rep), ["patch_rebase"])
        later = self.SUN + dt.timedelta(days=1)
        state, rep = audit([self.ma(self.entry("watching"), self.facts(changed=True))], now=later, state=state)
        self.assertEqual(self.kinds(rep), [])  # posted once
        self.assertEqual(self.kinds(rep, "open_items"), ["patch_rebase"])
        # A read that failed keeps it open, never cleared
        state, rep = audit([self.ma(self.entry("watching"), self.facts(errors={"upstream": "HTTP 502"}) | {"upstream": None})],
                           now=later + dt.timedelta(days=1), state=state)
        self.assertEqual(self.kinds(rep, "open_items"), ["patch_rebase"])
        self.assertIn("⚠️ upstream changes not checked", render._patched_line(rep["patched"][0]))
        # Rebased (base_upstream moved past it): cleared, in the daily log only
        state, rep = audit([self.ma(self.entry("watching"), self.facts())], now=later + dt.timedelta(days=2), state=state)
        self.assertEqual(self.kinds(rep, "open_items"), [])
        self.assertEqual([c["kind"] for c in rep["cleared_today"]], ["patch_rebase"])
        self.assertIsNone(render.needs_you(rep))

    def test_facts_from_before_the_section_keep_items_open(self):
        state, _ = audit([self.ma(self.entry("watching"), self.facts(provenance=False))], now=self.SUN)
        _, rep = audit([self.ma(self.entry("watching"), None)], now=self.SUN + dt.timedelta(days=1), state=state)
        self.assertEqual(self.kinds(rep, "open_items"), ["patch_provenance"])

    def test_back_clears_ready_to_go_back_and_waits_7_days(self):
        state, rep = audit([self.ma(self.entry("watching"), self.facts(pr="merged", in_latest=True))], now=self.SUN)
        self.assertEqual(self.kinds(rep), ["patch_back"])
        back = self.entry("back", since="2026-12-14")
        state, rep = audit([self.ma(back, None)], now=self.SUN + dt.timedelta(days=1), state=state)
        self.assertEqual(self.kinds(rep, "open_items"), [])  # stage moved: "ready to go back" cleared
        _, rep = audit([self.ma(back, None)], now=at("2026-12-21T20:00:00"), state=state)
        self.assertEqual(self.kinds(rep), [])  # 7 days at back: not yet
        _, rep = audit([self.ma(back, None)], now=at("2026-12-22T20:00:00"), state=state)
        self.assertEqual(self.kinds(rep), ["patch_back_stage"])
        self.assertIn("MA 194th: at stage back for 8 days",
                      next(it["what"] for it in rep["new_items"] if it["kind"] == "patch_back_stage"))

    def test_the_weekly_section(self):
        tx = repo("TX 90R", daily(50, 3, lambda k: fresh(), end="2026-12-13T05:00:00"), runner="self-hosted",
                  session="90R", state="tx", local_reason="the state's FTP server resets GitHub's runners")
        _, rep = audit([self.ma(self.entry("watching", since="2026-12-12"), self.facts()), tx], now=self.SUN)
        text = render.weekly(rep)
        self.assertIn("**Patched scrapers** (our fix of an OpenStates scraper, until OpenStates releases it):\n"
                      "- MA 194th: watching, day 1 (since 2026-12-12); openstates/openstates-scrapers#6138 open; "
                      "`scrapers/ma/bills.py` unchanged upstream since ca6b4f69b; PROVENANCE.md present.\n"
                      "**Staying local** (on the home runner for good): TX 90R (the state's FTP server resets "
                      "GitHub's runners).", text)
        self.assertNotIn("Patched scrapers", render.daily_log(rep))  # weekly only
        _, rep = audit([repo("OH", daily(1, 1, lambda k: fresh(), end="2026-12-13T05:00:00"))], now=self.SUN)
        self.assertNotIn("Patched scrapers", render.weekly(rep))  # older facts, or neither kind: no section

    def test_a_failed_patch_read_is_in_the_daily_log(self):
        # Review #629, 1: not only in Sunday's section.
        f = self.facts(errors={"pr": "HTTP 502: Bad Gateway", "provenance": "HTTP 502: Bad Gateway"})
        f.update(pr=None, provenance=None)
        _, rep = audit([self.ma(self.entry("watching"), f)])
        self.assertIn("MA 194th: patch pr: HTTP 502: Bad Gateway", rep["unreadable"])
        self.assertIn("MA 194th: patch provenance: HTTP 502: Bad Gateway", rep["unreadable"])
        log = render.daily_log(rep)
        self.assertIn("**Couldn't read:**", log)
        self.assertNotIn("all inputs read", log)
        _, rep = audit([self.ma(self.entry("watching"), None)])  # nothing read at all
        self.assertIn("MA 194th: patch facts not read", rep["unreadable"])
        _, rep = audit([self.ma(self.entry("back", since="2026-12-09"), None)])  # back: nothing to read
        self.assertEqual([u for u in rep["unreadable"] if "patch" in u], [])

    def test_rebase_names_the_newest_change_and_since(self):
        f = self.facts()
        f["files"] = ["a.py", "b.py"]
        f["upstream"] = {"a.py": {"changed": True, "sha": "1", "date": "2026-12-05T00:00:00Z", "html_url": "old"},
                         "b.py": {"changed": True, "sha": "2", "date": "2026-12-12T00:00:00Z", "html_url": "new"}}
        _, rep = audit([self.ma(self.entry("watching"), f)], now=self.SUN)
        it = next(i for i in rep["new_items"] if i["kind"] == "patch_rebase")
        self.assertEqual((it["since"], it["evidence"]), ("2026-12-05T00:00:00Z", "new"))
        self.assertIn("upstream changed `a.py`, `b.py` since our base ca6b4f69b (newest 2026-12-12)", it["what"])
        self.assertIn("and `since`; if the fix's code changed, check it again, otherwise move `checked_commit`", it["check"])

    def test_a_closed_pr_has_a_choice_that_clears_it(self):
        state, rep = audit([self.ma(self.entry("watching"), self.facts(pr="closed"))], now=self.SUN)
        it = next(i for i in rep["new_items"] if i["kind"] == "patch_pr_closed")
        self.assertIn("remove `our_pr`, `stage: upstream`", it["check"])
        f = self.facts()
        f.update(pr=None)  # no our_pr: the PR isn't read
        _, rep = audit([self.ma(self.entry("upstream", our_pr=None), f)], now=self.SUN + dt.timedelta(days=1),
                       state=state)
        self.assertEqual([c["kind"] for c in rep["cleared_today"]], ["patch_pr_closed"])

    def test_settings_are_known(self):
        doc = {"states": {"ma": {"patch_back_days": 3, "why": "a slow site"}}}
        self.assertEqual(settings_mod.check(doc), [])
        vals, _ = settings_mod.resolve(doc, "ma", "194th", "self-hosted")
        self.assertEqual(vals["patch_back_days"], 3)
        # 3 clean days went with the checked rule (Tamara, 01-01): the old setting is refused, not ignored
        self.assertNotIn("patch_clean_days", settings_mod.KNOWN_SETTINGS)
        self.assertTrue(settings_mod.check({"states": {"ma": {"patch_clean_days": 3, "why": "x"}}}))

    def test_a_since_that_isnt_a_date_is_refused_by_jurisdictions(self):
        import fetch
        jur = fetch._jurisdictions_module()
        with self.assertRaises(SystemExit) as e:
            jur.check_patch("ma 194th", {**self.entry("test"), "since": "2026-12-32"}, "openstates/scrapers:latest",
                            "openstates/scrapers:latest")
        self.assertIn("isn't a real date", str(e.exception))


class PatchFacts(unittest.TestCase):
    """fetch.fetch_patch with a stand-in API: public reads only, and a failed read is never a quiet result."""
    P = PatchedScrapers

    def api(self, pr="open", contains=True, changed=False, provenance=True, fail=()):
        import fetch
        from github_api import ApiError
        up, b, f = fetch.UPSTREAM, self.P.BASE, self.P.FIX
        answers = {
            f"repos/{up}/pulls/6138": {"state": "closed" if pr != "open" else "open", "merged": pr == "merged",
                                       "merged_at": "2026-12-12T10:00:00Z" if pr == "merged" else None,
                                       "closed_at": None, "merge_commit_sha": self.P.MERGE, "html_url": "u"},
            f"repos/{up}/actions/workflows/docker.yml/runs?status=success&per_page=1":
                {"workflow_runs": [{"head_sha": self.P.HEAD, "created_at": "2026-12-12T11:00:00Z"}]},
            f"repos/{up}/compare/{self.P.MERGE}...{self.P.HEAD}?per_page=1": {"status": "ahead" if contains else "behind"},
            f"repos/tamara-builds/openstates-scrapers/compare/{b}...{f}": {"files": [{"filename": "scrapers/ma/bills.py"}]},
            f"repos/{up}/commits?sha=main&path=scrapers/ma/bills.py&per_page=1":
                [{"sha": "c1", "commit": {"committer": {"date": "2026-12-12T08:00:00Z"}}}],
            f"repos/{up}/compare/c1...{b}?per_page=1": {"status": "diverged" if changed else "ahead"},
        }
        if provenance:
            answers["repos/data/ma-194th/contents/PROVENANCE.md"] = {"name": "PROVENANCE.md"}
        calls = []

        class Api:
            def get(self, path):
                calls.append(path)
                if any(x in path for x in fail):
                    raise ApiError(502, "Bad Gateway")
                if path not in answers:
                    raise ApiError(404, "Not Found")
                return answers[path]
        return Api(), calls

    def fetch(self, stage="watching", **kw):
        import fetch
        api, calls = self.api(**kw)
        r = {"data": "data/ma-194th", "patch": self.P.entry(self.P, stage)}
        return fetch.fetch_patch(api, r), calls

    def test_open_pr_unchanged_file(self):
        f, calls = self.fetch()
        self.assertEqual((f["pr"]["state"], f["latest"], f["files"], f["provenance"], f["errors"]),
                         ("open", None, ["scrapers/ma/bills.py"], True, {}))
        self.assertFalse(f["upstream"]["scrapers/ma/bills.py"]["changed"])
        self.assertFalse(any("docker.yml" in c for c in calls))  # not merged: latest isn't read

    def test_merged_and_in_latest_skips_the_rebase_check(self):
        f, calls = self.fetch(pr="merged")
        self.assertTrue(f["latest"]["contains_fix"])
        self.assertIsNone(f["upstream"])
        self.assertFalse(any("/commits?" in c for c in calls))
        f, _ = self.fetch(pr="merged", contains=False)
        self.assertFalse(f["latest"]["contains_fix"])

    def test_changed_upstream_and_no_provenance(self):
        f, _ = self.fetch(changed=True, provenance=False)
        self.assertTrue(f["upstream"]["scrapers/ma/bills.py"]["changed"])
        self.assertIs(f["provenance"], False)  # a 404: missing, not "not checked"

    def test_a_failed_read_is_named(self):
        f, _ = self.fetch(fail=("pulls/", "contents/"))
        self.assertIsNone(f["pr"])
        self.assertIsNone(f["provenance"])
        self.assertEqual(sorted(f["errors"]), ["pr", "provenance", "upstream"])  # upstream: PR state unknown
        f, _ = self.fetch(fail=("/commits?",))
        self.assertEqual(sorted(f["errors"]), ["upstream"])

    def test_a_failed_pr_read_skips_the_upstream_check(self):
        # Review #629, 2: merged or not is unknown, so no "rebase" from the merge's own change.
        f, calls = self.fetch(pr="merged", changed=True, fail=("pulls/",))
        self.assertIsNone(f["upstream"])
        self.assertEqual(sorted(f["errors"]), ["pr", "upstream"])
        self.assertFalse(any("/commits?" in c for c in calls))
        _, rep = audit([PatchedScrapers.ma(PatchedScrapers(), PatchedScrapers.entry(PatchedScrapers, "watching"), f)])
        self.assertFalse([it for it in rep["new_items"] if it["kind"] == "patch_rebase"])

    def test_file_names_are_quoted_and_capped(self):
        import fetch
        api, calls = self.api()
        b, fx = self.P.BASE, self.P.FIX
        cmp = f"repos/tamara-builds/openstates-scrapers/compare/{b}...{fx}"
        original = api.get

        def get(path, names=["scrapers/ma/a b#1.py"]):
            if path == cmp:
                return {"files": [{"filename": n} for n in names]}
            return original(path) if "a%20b%231.py" not in path else []
        api.get = get
        r = {"data": "data/ma-194th", "patch": self.P.entry(self.P, "watching")}
        f = fetch.fetch_patch(api, r)
        self.assertEqual(f["upstream"], {"scrapers/ma/a b#1.py": {"changed": False}})
        api.get = lambda path: {"files": [{"filename": f"f{i}.py"} for i in range(21)]} if path == cmp else original(path)
        calls.clear()
        f = fetch.fetch_patch(api, r)
        self.assertIsNone(f["files"])
        self.assertIn("21 files differ", f["errors"]["files"])
        self.assertFalse(any("/commits?" in c for c in calls))

    def test_only_published_stages_are_read(self):
        import fetch
        self.assertEqual(fetch.patch_fetched(), {"running-patched", "upstream", "watching"})
        self.assertIs(fetch.patch_fetched(), fetch._jurisdictions_module().PATCH_ON_OUR_IMAGE)  # one copy

    def test_jurisdictions_yml_carries_patch_and_local_reason(self):
        import fetch
        text = (HERE.parent / "pipeline-manager" / "jurisdictions.yml").read_text()
        repos = fetch.repos_from_jurisdictions(text)
        pairs, _ = fetch._jurisdictions_module().load_pairs(yaml.safe_load(text))
        self.assertEqual({r["scraper"]: r["patch"] for r in repos if r["patch"]},
                         {p["scraper_full"]: p["patch"] for p in pairs if p["patch"]})
        self.assertEqual({r["scraper"] for r in repos if r["local_reason"]},
                         {p["scraper_full"] for p in pairs if p["settings"].get("local_reason")})


class VoteKeyRenames(unittest.TestCase):
    """Format's likely vote-key renames (#684): a pair in the data repo's .windycivi/vote_key_renames.jsonl that no
    manifest in .windycivi/relabels/ lists is pending. One Needs-you line per repo while any is, for the relabel."""
    NIGHT = "2026-12-16T05:40:00Z"  # format writes it in UTC: the scrape's commit time

    @staticmethod
    def pair(n, night=NIGHT, rule="added_day", **kw):
        # The line #684's BillGuards._record_renames writes (at 436b96c): RENAME_FIELDS plus state, sorted keys
        e = {"bill": f"S{n}", "new_id": f"ocd-vote/{n}~1", "new_key": f"S{n}_SLA_2026-02-05",
             "new_keys": [f"S{n}_SLA_2026-02-05"], "night": night,
             "old_ids": [f"ocd-vote/{n}"], "old_key": f"S{n}_SLA", "path": f"country:us/state:nj/sessions/222/bills/S{n}",
             "rule": rule, "session": "222", "state": "nj", "vote": "identical"}
        e.update(kw)
        return e

    @staticmethod
    def relabelled(pair):
        # A relabel manifest's line (#688): the same (path, old_key, new_key), its action and what it did
        return {**{k: pair[k] for k in ("path", "old_key", "new_key", "rule", "vote", "night")}, "action": "relabelled",
                "id": pair["old_ids"][0], "relabelled_lines": 1, "reided_lines": 1, "commit_before": "abc1234"}

    @staticmethod
    def manifest(pair, action, **kw):
        # Any manifest line (#688): its action, plus fields the auditor doesn't read (a note in prose); kept's reason
        # defaults to person_separate, as #688's
        return {**{k: pair[k] for k in ("path", "old_key", "new_key")}, "action": action,
                **({"reason": "person_separate"} if action == "kept" else {}),
                "note": "a person looked at the roll calls: see the PR",
                **{k: pair[k] for k in ("rule", "vote", "night")}, "commit_before": "abc1234", **kw}

    @staticmethod
    def declined(pair, reason):
        return {**{k: pair[k] for k in ("path", "old_key", "new_key", "rule", "vote", "night")}, "action": "declined",
                "reason": reason, "commit_before": "abc1234"}

    @staticmethod
    def jsonl(entries):
        return "".join(json.dumps(e, sort_keys=True) + "\n" for e in entries)

    def fetched(self, renames=None, manifests=None, listing=None, fail=(), returns=None):
        """fetch.fetch_repo with a stand-in API: only the data repo's two places answer; every other read is a 404.
        Returns (vote_key_renames, its errors, the calls to the data repo); self._limits holds each read's max_bytes.
        With returns (vote_key_returns.jsonl's text), self._returns is what fetch read of it, self._returns_calls
        the calls for it."""
        import fetch
        from github_api import ApiError
        calls, limits, returns_calls = [], [], []
        self._limits, self._returns_calls = limits, returns_calls

        class Api:
            def get(self, path):
                if path == "repos/org/nj-222-scraper":  # the scraper repo exists (its workflow reads are 404s)
                    return {}
                if path.startswith("repos/data/nj-222/"):
                    calls.append(path)
                    if path == f"repos/data/nj-222/contents/{fetch.RELABELS_DIR}" and (manifests is not None or listing):
                        return listing if listing is not None else [
                            {"name": n, "type": "file", "size": len(manifests[n].encode())} for n in sorted(manifests)
                        ] + [{"name": "notes", "type": "dir"}]
                raise ApiError(404, "Not Found")

            def get_pages(self, path, key, max_pages=5):
                raise ApiError(404, "Not Found")

            def raw(self, repo, path, ref=None, max_bytes=None):
                if repo == "data/nj-222":
                    calls.append(path)
                    if "vote_key_renames" in path or "relabels" in path:
                        limits.append(max_bytes)
                    if any(x in path for x in fail):
                        raise ApiError(502, "Bad Gateway")
                    if path == fetch.RENAMES_FILE and renames is not None:
                        return renames
                    if path == fetch.RETURNS_FILE:
                        returns_calls.append(max_bytes)
                        if returns is not None:
                            return returns
                    name = path.rsplit("/", 1)[-1]
                    if path.startswith(fetch.RELABELS_DIR + "/") and name in (manifests or {}):
                        return manifests[name]
                raise ApiError(404, "Not Found")
        r = fetch.fetch_repo(Api(), {"name": "NJ 222", "scraper": "org/nj-222-scraper", "data": "data/nj-222",
                                     "kind": "pair", "state": "nj", "session": "222"}, NOW, "2026-12-01", set())
        calls = [c for c in calls if "vote_key_renames" in c or "relabels" in c]  # this read's calls only
        self._last, self._returns = r["errors"], r["vote_key_returns"]
        return r["vote_key_renames"], [e for e in r["errors"] if e.startswith(fetch.RENAMES_READ)], calls

    def fetched_errors(self, renames, manifests):
        """Every error line fetch_repo gives for the vote-key reads (both prefixes)."""
        import fetch
        self.fetched(renames, manifests)
        return [e for e in self._last if e.startswith((fetch.RENAMES_READ, fetch.RELABELS_NOTE))]

    @staticmethod
    def core(vk):
        return {k: vk[k] for k in ("pending", "person", "pairs", "done", "kept")}

    def nj(self, vk, runs_end="2026-12-10T05:00:00", days=4, **kw):
        return repo("NJ 222", daily(1, days, lambda k: fresh(), end=runs_end), session="222", state="nj",
                    vote_key_renames=vk, **kw)

    def test_pending_is_in_the_renames_file_and_no_manifest(self):
        pairs = [self.pair(n) for n in range(10)] + [self.pair(n, rule="added_part", night="2026-12-17T10:10:00Z")
                                                     for n in range(10, 12)]
        vk, errors, calls = self.fetched(self.jsonl(pairs))
        self.assertEqual((self.core(vk), errors), ({"pending": {"2026-12-16T05:40:00Z": {"added_day": 10},
                                                                "2026-12-17T10:10:00Z": {"added_part": 2}},
                                                    "person": {}, "pairs": 12, "done": 0, "kept": 0}, []))
        self.assertEqual(calls, [".windycivi/vote_key_renames.jsonl", "repos/data/nj-222/contents/.windycivi/relabels"])
        # Two manifests cover 3 pairs (one twice); a file named otherwise isn't a manifest
        m = {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl([self.relabelled(pairs[0]), self.relabelled(pairs[1])]),
             "2027-01-06-vote-keys-def5678.jsonl": self.jsonl([self.relabelled(pairs[1]), self.relabelled(pairs[10])]),
             "README.md": "not a manifest"}
        vk, errors, calls = self.fetched(self.jsonl(pairs), m)
        self.assertEqual((self.core(vk), errors), ({"pending": {"2026-12-16T05:40:00Z": {"added_day": 8},
                                                                "2026-12-17T10:10:00Z": {"added_part": 1}},
                                                    "person": {}, "pairs": 12, "done": 3, "kept": 0}, []))
        self.assertEqual(len(calls), 4)  # renames file, listing, the two manifests
        # Every pair relabelled: none pending
        vk, _, _ = self.fetched(self.jsonl(pairs), {"2027-01-05-vote-keys-abc1234.jsonl":
                                                    self.jsonl(self.relabelled(p) for p in pairs)})
        self.assertEqual(self.core(vk), {"pending": {}, "person": {}, "pairs": 12, "done": 12, "kept": 0})

    def test_missing_files_are_none(self):
        self.assertEqual(self.fetched(), (None, [], [".windycivi/vote_key_renames.jsonl"]))  # 1 call, no listing
        vk, _, _ = self.fetched(self.jsonl([self.pair(1)]).rstrip("\n"))  # no newline at the end
        self.assertEqual(vk["pending"], {self.NIGHT: {"added_day": 1}})
        vk, errors, _ = self.fetched(self.jsonl([self.pair(1)]))  # no relabels folder
        self.assertEqual((vk["pending"], errors), ({self.NIGHT: {"added_day": 1}}, []))
        _, rep = audit([self.nj(None)])
        self.assertEqual((rep["new_items"], rep["unreadable"]), ([], []))

    def test_malformed_lines_are_named(self):
        good = self.jsonl([self.pair(1)])
        cases = [(good + "{not json\n", None, ".windycivi/vote_key_renames.jsonl line 2: not JSON"),
                 ("[1]\n", None, ".windycivi/vote_key_renames.jsonl line 1: not a JSON object"),
                 (self.jsonl([self.pair(1, old_key=None)]), None, "line 1: no old_key"),
                 (self.jsonl([self.pair(1, night="yesterday")]), None, "unreadable night `'yesterday'`"),
                 (self.jsonl([self.pair(1, vote="maybe")]), None, "unknown vote `'maybe'`"),
                 (self.jsonl([{k: v for k, v in self.pair(1).items() if k != "vote"}]), None, "line 1: no vote"),
                 (good, {"2027-01-05-vote-keys-abc1234.jsonl": '{"path": "x"}\n'},
                  ".windycivi/relabels/2027-01-05-vote-keys-abc1234.jsonl line 1: no old_key, new_key")]
        for renames, manifests, why in cases:
            vk, errors, _ = self.fetched(renames, manifests)
            self.assertIsNone(vk, why)
            self.assertEqual(len(errors), 1, why)
            self.assertIn(why, errors[0])
        vk, errors, _ = self.fetched(good, listing={"name": "relabels", "type": "file"})
        self.assertIn("is not a folder", errors[0])
        vk, errors, _ = self.fetched(good, {"2027-01-05-vote-keys-abc1234.jsonl": ""}, fail=("relabels/",))
        self.assertIn("502", errors[0])  # a failed read, not "none relabelled"

    def ambiguous_group(self, bill="A4071", night=NIGHT):
        # NJ's A4071 upper (#684): two identical new keys could each be the old vote: one line per candidate
        old, keys = f"{bill}_upper_3RDG_FINAL_PASSAGE", [f"{bill}_upper_3RDG_FINAL_PASSAGE_2026-03-23",
                                                         f"{bill}_upper_3RDG_FINAL_PASSAGE_2026-03-23_2"]
        return [self.pair(0, bill=bill, path=f"country:us/state:nj/sessions/222/bills/{bill}", old_key=old, new_key=k,
                          new_keys=keys, vote="ambiguous", night=night, rule=rule)
                for k, rule in zip(keys, ("added_day", "added_part"))]

    def test_ambiguous_pairs_count_per_group_until_every_candidate_is_done(self):
        plain = [self.pair(n) for n in range(3)]
        groups = self.ambiguous_group() + self.ambiguous_group("A4077")
        vk, errors, _ = self.fetched(self.jsonl(plain + groups))
        self.assertEqual((self.core(vk), vk["groups"], vk["largest_group"], errors),
                         ({"pending": {self.NIGHT: {"added_day": 3}}, "person": {self.NIGHT: {"ambiguous": 4}},
                           "pairs": 7, "done": 0, "kept": 0}, {self.NIGHT: 2}, 2, []))
        m = "2027-01-05-vote-keys-abc1234.jsonl"
        # A person decides A4071 upper: one candidate is the old vote (relabelled), the other a roll call of its own
        # (kept): the group is done; A4077 still waits
        vk, _, _ = self.fetched(self.jsonl(plain + groups), {m: self.jsonl([self.relabelled(groups[0]),
                                                                            self.manifest(groups[1], "kept")])})
        self.assertEqual((vk["pending"], vk["person"], vk["done"], vk["kept"]),
                         ({self.NIGHT: {"added_day": 3}}, {self.NIGHT: {"ambiguous": 2}}, 2, 1))
        self.assertEqual(vk["groups"], {self.NIGHT: 1})
        # One relabelled and one declined: not decided, still a group for a person (its open candidate)
        vk, _, _ = self.fetched(self.jsonl(plain + groups), {m: self.jsonl([self.relabelled(groups[0]),
                                                                            self.declined(groups[1], "ambiguous")])})
        self.assertEqual((vk["person"], vk["groups"]), ({self.NIGHT: {"ambiguous": 3}}, {self.NIGHT: 2}))
        # One relabelled, the other in no manifest: not decided either
        vk, _, _ = self.fetched(self.jsonl(plain + groups), {m: self.jsonl([self.relabelled(groups[0])])})
        self.assertEqual(vk["person"], {self.NIGHT: {"ambiguous": 3}})
        # Both declined: one group, under its reason
        vk, _, _ = self.fetched(self.jsonl(plain + groups), {m: self.jsonl(self.declined(g, "old_key_two_ids")
                                                                           for g in groups[:2])})
        self.assertEqual((vk["person"], vk["groups"]), ({self.NIGHT: {"old_key_two_ids": 2, "ambiguous": 2}},
                                                        {self.NIGHT: 1}))
        # Declined first, kept by a later manifest: done (a kept line wins over an earlier decline)
        later = {m: self.jsonl(self.declined(g, "ambiguous") for g in groups[:2]),
                 "2027-01-09-vote-keys-def5678.jsonl": self.jsonl([self.manifest(groups[0], "kept"),
                                                                   self.relabelled(groups[1])])}
        vk, _, _ = self.fetched(self.jsonl(plain + groups), later)
        self.assertEqual((vk["person"], vk["done"], vk["kept"]), ({self.NIGHT: {"ambiguous": 2}}, 2, 1))

    def test_ambiguous_groups_are_shown_apart(self):
        end = "2026-12-17T05:00:00"
        vk = {"pending": {self.NIGHT: {"added_day": 1811}}, "person": {self.NIGHT: {"ambiguous": 2}},
              "groups": {self.NIGHT: 1}, "largest_group": 2, "pairs": 1813, "done": 0}
        _, rep = audit([self.nj(vk, runs_end=end)], now=at("2026-12-17T20:00:00"))
        self.assertEqual([(it["count"], it["what"]) for it in rep["new_items"]],
                         [(1813, "NJ 222: 1,811 likely vote-key renames (the same vote logged again under a new key, so "
                                 "readers read it twice); a relabel OK is waiting; 2 more for a person to decide (2 in 1 "
                                 "ambiguous group, where two new keys could be the one old vote)")])
        self.assertIn("for the rest, each ambiguous group in .windycivi/vote_key_renames.jsonl (its `new_keys` are the "
                      "candidates): decide whether old and new key are one roll call", render.needs_you(rep))
        # Every plain pair relabelled, the group not yet decided: still open, and it says so
        left = {"pending": {}, "person": {self.NIGHT: {"ambiguous": 2}}, "groups": {self.NIGHT: 1}, "largest_group": 2,
                "pairs": 1813, "done": 1811}
        _, rep = audit([self.nj(left, runs_end=end)], now=at("2026-12-17T20:00:00"))
        self.assertEqual([(it["kind"], it["what"]) for it in rep["new_items"]],
                         [("vote_key_person", "NJ 222: 2 likely vote-key renames for a person to decide (2 in 1 "
                           "ambiguous group, where two new keys could be the one old vote); 1,811 of 1,813 relabelled")])

    def test_nj_222s_real_file(self):
        """nj-222's vote_key_renames.jsonl as #684 wrote it at 436b96c (from Pipeline; public data), gzipped."""
        import fetch
        import gzip
        import hashlib
        raw = gzip.decompress((HERE / "fixtures/nj-222-vote_key_renames-436b96c.jsonl.gz").read_bytes())
        self.assertEqual(hashlib.sha256(raw).hexdigest(), "6434bc3c1b16b8f1be5ed1443a58083b9d338beadd654abc7bb8d886aeefb682")
        lines = [json.loads(line) for line in raw.decode().splitlines()]
        self.assertEqual([sum(1 for e in lines if e["vote"] == v) for v in ("identical", "differs", "ambiguous")],
                         [1810, 1, 2])
        vk = fetch.pending_renames(raw.decode(), {})
        night = "2026-12-16T00:43:28Z"
        self.assertEqual((vk["person"], vk["groups"], vk["pairs"], vk["done"], list(vk["pending"])),
                         ({night: {"ambiguous": 2}}, {night: 1}, 1813, 0, [night]))
        self.assertEqual(sum(vk["pending"][night].values()), 1811)

    def test_review_687_lines_end_at_newline_only(self):
        # #684 writes ensure_ascii=False: a key with U+2028 or U+0085 is one line, not a broken one
        odd = [self.pair(1, new_key="S1_SLA\u20282026-02-05"), self.pair(2, old_key="S2\x85SLA")]
        text = "".join(json.dumps(e, sort_keys=True, ensure_ascii=False) + "\n" for e in odd)
        self.assertEqual(len(text.splitlines()), 4)  # what splitlines() would have read
        vk, errors, _ = self.fetched(text)
        self.assertEqual((vk["pairs"], vk["pending"], errors), (2, {self.NIGHT: {"added_day": 2}}, []))

    def test_review_687_nothing_escapes_and_nothing_long_is_echoed(self):
        cases = [(self.jsonl([self.pair(1, night="0001-01-01T00:00:00+01:00")]), "line 1: unreadable night"),  # Overflow
                 ("[" * 100000 + "\n", "RecursionError reading it"),
                 (self.jsonl([self.pair(1, rule="@everyone")]), "line 1: unknown rule `'@everyone'`"),
                 (self.jsonl([self.pair(1, rule="[x](https://example)")]), "line 1: unknown rule"),
                 (self.jsonl([self.pair(1), self.pair(2, rule="x" * 100000)]), "line 2: unknown rule `'xxx"),
                 (self.jsonl([self.pair(1, vote="v" * 100000)]), "line 1: unknown vote `'vvv"),
                 (self.jsonl([self.pair(1, night="n" * 100000)]), "line 1: unreadable night `'nnn"),
                 # a mention or markdown in any field the error shows: inert, and a backtick can't close the span
                 (self.jsonl([self.pair(1, vote="@someone")]), "line 1: unknown vote `'@someone'`"),
                 (self.jsonl([self.pair(1, night="`@someone` [x](https://e)")]),
                  "line 1: unreadable night `'@someone [x](https://e)'`")]
        import re
        for text, why in cases:
            vk, errors, _ = self.fetched(text)
            self.assertIsNone(vk, why)
            self.assertEqual(len(errors), 1, why)
            self.assertIn(why, errors[0])
            self.assertLess(len(errors[0]), 200, why)
            # As posted: every "@" (and link) is inside a code span, none bare
            _, rep = audit([self.nj(None, runs_end="2026-12-10T05:00:00", errors=errors)])
            line = next(x for x in render.daily_log(rep).split("\n") if x.startswith("**Couldn't read:**"))
            self.assertIn(errors[0], line)
            bare = re.sub(r"`[^`]*`", "", line)
            self.assertNotIn("@", bare, line)
            self.assertNotIn("](", bare, line)
        # A misnamed manifest's name (the other data-repo value in "Couldn't read") is inert too
        m = {"@someone [x](https://e).jsonl": "", "`@a`.jsonl": ""}
        named = self.fetched_errors(self.jsonl([self.pair(1)]), m)
        self.assertEqual(len(named), 1)  # one line naming both
        for e in named:
            self.assertNotIn("@", re.sub(r"`[^`]*`", "", e), e)

    def test_review_687_misnamed_manifest_is_named_and_too_many_are_refused(self):
        import fetch
        p = self.pair(1)
        m = {"2027-01-05-vote-keys-abc1234.jsonl": "", "relabel-nj.jsonl": self.jsonl([self.relabelled(p)]),
             "README.md": "notes"}
        vk, errors, _ = self.fetched(self.jsonl([p]), m)
        self.assertEqual(vk["pending"], {self.NIGHT: {"added_day": 1}})  # the misnamed file relabels nothing
        r_errors = self.fetched_errors(self.jsonl([p]), m)
        self.assertEqual([e for e in r_errors if e.startswith(fetch.RELABELS_NOTE)],
                         ["vote-key relabels: .windycivi/relabels/`'relabel-nj.jsonl'` not read (a manifest is named "
                          "<YYYY-MM-DD>-vote-keys-<commit7>.jsonl), so it relabels nothing"])
        many = {f"2027-01-05-vote-keys-{n:07x}.jsonl": "" for n in range(fetch.MAX_MANIFESTS + 1)}
        vk, errors, calls = self.fetched(self.jsonl([p]), many)
        self.assertIsNone(vk)
        self.assertIn("201 manifests in .windycivi/relabels (over 200): not read", errors[0])
        self.assertEqual(len(calls), 2)  # none of them read

    def test_review_687_a_renames_file_gone_keeps_the_open_item(self):
        vk = {"pending": {self.NIGHT: {"added_day": 3}}, "person": {}, "pairs": 3, "done": 0}
        s1, _ = audit([self.nj(vk, runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        s2, rep = audit([self.nj(None, runs_end="2026-12-17T05:00:00", days=5)], now=at("2026-12-17T20:00:00"), state=s1)
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["vote_keys:org/nj-222-scraper"], []))
        self.assertIn("NJ 222: vote-key renames: .windycivi/vote_key_renames.jsonl is gone from data/nj-222, though it's "
                      "never removed and an item is open: kept as it was", rep["unreadable"])

    def test_review_687_plain_pairs_after_ambiguous_only_post(self):
        only = {"pending": {}, "person": {self.NIGHT: {"ambiguous": 2}}, "groups": {self.NIGHT: 1}, "largest_group": 2,
                "pairs": 2, "done": 0}
        s1, rep1 = audit([self.nj(only, runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        self.assertEqual([it["kind"] for it in rep1["new_items"]], ["vote_key_person"])
        # New plain pairs: their own item, posted as new; the ambiguous-only item gives way to it
        plain = {"pending": {"2026-12-17T05:40:00Z": {"added_day": 4}}, "person": {self.NIGHT: {"ambiguous": 2}},
                 "groups": {self.NIGHT: 1}, "largest_group": 2, "pairs": 6,
                 "done": 0}
        s2, rep2 = audit([self.nj(plain, runs_end="2026-12-17T05:00:00", days=5)], now=at("2026-12-17T20:00:00"), state=s1)
        self.assertIn("- **NJ 222: 4 likely vote-key renames", render.needs_you(rep2))
        self.assertIn("; 2 more for a person to decide (2 in 1 ambiguous group, where two new keys could be the one "
                      "old vote)", render.needs_you(rep2))
        self.assertEqual([c["kind"] for c in rep2["cleared_today"]], ["vote_key_person"])
        # Relabelled, the group left: ambiguous-only again (the same item, back); then more plain pairs: "Back"
        left = {"pending": {}, "person": {self.NIGHT: {"ambiguous": 2}}, "groups": {self.NIGHT: 1}, "pairs": 6, "done": 4}
        s3, rep3 = audit([self.nj(left, runs_end="2026-12-18T05:00:00", days=6)], now=at("2026-12-18T20:00:00"), state=s2)
        self.assertEqual([it["kind"] for it in rep3["back_items"]], ["vote_key_person"])
        again = {"pending": {"2026-12-19T05:40:00Z": {"added_part": 1}}, "person": {self.NIGHT: {"ambiguous": 2}},
                 "groups": {self.NIGHT: 1}, "pairs": 7,
                 "done": 4}
        _, rep4 = audit([self.nj(again, runs_end="2026-12-19T05:00:00", days=7)], now=at("2026-12-19T20:00:00"), state=s3)
        self.assertIn("- Back: **NJ 222: 1 likely vote-key rename (the same vote", render.needs_you(rep4))

    def real_nj_222(self):
        import gzip
        raw = gzip.decompress((HERE / "fixtures/nj-222-vote_key_renames-436b96c.jsonl.gz").read_bytes()).decode()
        return raw, [json.loads(line) for line in raw.splitlines()]

    # #688's proof on nj-222 (head 70ab3d4, from Pipeline): the 7 pairs it declines, (path, old_key, new_key, reason)
    NJ_222_DECLINED = [
        ("A4071", "A4071_lower_MOTION_TAB_MOTION", "A4071_lower_MOTION_TAB_MOTION_2026-03-23", "old_key_two_ids"),
        ("A4071", "A4071_upper_3RDG_FINAL_PASSAGE", "A4071_upper_3RDG_FINAL_PASSAGE_2026-03-23", "ambiguous"),
        ("A4071", "A4071_upper_3RDG_FINAL_PASSAGE", "A4071_upper_3RDG_FINAL_PASSAGE_2026-03-23_2", "ambiguous"),
        ("A4077", "A4077_lower_MOTION_TAB_MOTION", "A4077_lower_MOTION_TAB_MOTION_2026-06-30", "old_key_two_ids"),
        ("S1270", "S1270_upper_Reported_out_of_Senate_committee_with_amendments_SBA",
         "S1270_upper_Reported_out_of_Senate_committee_with_amendments_SBA_2026-06-24", "old_key_two_ids"),
        ("S3612", "S3612_upper_Reported_out_of_Senate_committee_with_amendments_SBA",
         "S3612_upper_Reported_out_of_Senate_committee_with_amendments_SBA_2026-06-24", "old_key_two_ids"),
        ("S420", "S420_upper_RECONSIDER", "S420_upper_RECONSIDER_2026-03-23", "old_key_two_ids")]
    # #688's decline codes (REASONS in actions/format/relabel_vote_keys.py at 70ab3d4)
    REASONS_688 = ("extra_rule", "ambiguous", "twins", "chain", "key_missing", "n_has_earlier_lines",
                   "new_key_night_differs", "old_key_returned", "old_key_two_ids", "old_ids_differ", "old_id_third_key",
                   "old_key_still_scraped", "new_key_not_scraped", "readers_count", "no_such_bill", "no_round_trip")
    # Three real lines of its manifests, one of each action, verbatim
    NJ_222_RELABELLED = {"path": "country:us/state:nj/sessions/222/bills/A1008", "old_key": "A1008_lower_Reported_favorably_out_of_committee_APS", "new_key": "A1008_lower_Reported_favorably_out_of_committee_APS_2026-05-28", "action": "relabelled", "id": "20260528T040000Z.vote_event.pass.lower", "rule": "added_day", "vote": "identical", "night": "2026-12-16T00:43:28Z", "relabelled_lines": [1], "reided_lines": [{"line": 2, "old_id": "20260528T040000Z.vote_event.pass.lower~88a64b5c"}], "commit_before": "4765fba868467ba5c060db99c9ccba23f06a65dc", "scrape_head": "2fff96c8c7bac856cd408974531e81cc7fe9cf40", "last_processed_sha": "2fff96c8c7bac856cd408974531e81cc7fe9cf40"}  # noqa: E501
    NJ_222_DECLINED_LINE = {"path": "country:us/state:nj/sessions/222/bills/A4071", "old_key": "A4071_upper_3RDG_FINAL_PASSAGE", "new_key": "A4071_upper_3RDG_FINAL_PASSAGE_2026-03-23", "action": "declined", "reason": "ambiguous", "note": "two or more new keys could be the old vote; a person decides", "rule": "added_day", "vote": "ambiguous", "night": "2026-12-16T00:43:28Z", "commit_before": "4765fba868467ba5c060db99c9ccba23f06a65dc", "scrape_head": "2fff96c8c7bac856cd408974531e81cc7fe9cf40", "last_processed_sha": "2fff96c8c7bac856cd408974531e81cc7fe9cf40"}  # noqa: E501
    NJ_222_KEPT = {"path": "country:us/state:nj/sessions/222/bills/A4071", "old_key": "A4071_upper_3RDG_FINAL_PASSAGE", "new_key": "A4071_upper_3RDG_FINAL_PASSAGE_2026-03-23_2", "action": "kept", "reason": "person_separate", "note": "proof only: not a person's decision", "rule": "added_part", "vote": "ambiguous", "night": "2026-12-16T00:43:28Z", "commit_before": "4765fba868467ba5c060db99c9ccba23f06a65dc", "scrape_head": "2fff96c8c7bac856cd408974531e81cc7fe9cf40", "last_processed_sha": "2fff96c8c7bac856cd408974531e81cc7fe9cf40"}  # noqa: E501

    def nj_222_relabel(self, lines):
        """A manifest as #688's proof on nj-222: 1,806 relabelled, and the real 7 declined with their reasons."""
        by = {(e["path"], e["old_key"], e["new_key"]): e for e in lines}
        out, skip = [], set()
        for bill, old, new, reason in self.NJ_222_DECLINED:
            ident = (f"country:us/state:nj/sessions/222/bills/{bill}", old, new)
            self.assertIn(ident, by)  # each is a pair of the real file
            out.append(self.declined(by[ident], reason))
            skip.add(ident)
        return out + [self.relabelled(e) for ident, e in by.items() if ident not in skip]

    def test_declines_nj_222_after_the_relabel_only_a_person_decides(self):
        import fetch
        raw, lines = self.real_nj_222()
        manifest = self.nj_222_relabel(lines)
        self.assertEqual([sum(1 for e in manifest if e["action"] == a) for a in ("relabelled", "declined")], [1806, 7])
        vk = fetch.pending_renames(raw, {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl(manifest)})
        night = "2026-12-16T00:43:28Z"
        self.assertEqual((self.core(vk), vk["groups"], vk["manifests"]),
                         ({"pending": {}, "person": {night: {"old_key_two_ids": 5, "ambiguous": 2}}, "pairs": 1813,
                           "done": 1806, "kept": 0}, {night: 1}, 1))
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        self.assertEqual([(it["kind"], it["count"], it["what"]) for it in rep["new_items"]],
                         [("vote_key_person", 7, "NJ 222: 7 likely vote-key renames for a person to decide (5 where the "
                           "old key named two roll calls; 2 in 1 ambiguous group, where two new keys could be the one "
                           "old vote); 1,806 of 1,813 relabelled")])
        text = render.needs_you(rep)
        self.assertNotIn("relabel OK", text)  # never an OK for pairs only a person can decide
        self.assertIn("Evidence: https://github.com/data/nj-222/tree/HEAD/.windycivi/relabels", text)
        # A person then decides A4071 upper: one candidate relabelled, the other kept as its own roll call
        a4071 = [e for e in lines if e["vote"] == "ambiguous"]
        decision = self.jsonl([self.relabelled(a4071[0]), self.manifest(a4071[1], "kept")])
        vk = fetch.pending_renames(raw, {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl(manifest),
                                         "2027-01-08-vote-keys-def5678.jsonl": decision})
        self.assertEqual((vk["pending"], vk["person"], vk["done"], vk["kept"]),
                         ({}, {night: {"old_key_two_ids": 5}}, 1808, 1))
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        self.assertEqual(rep["new_items"][0]["what"], "NJ 222: 5 likely vote-key renames for a person to decide (5 "
                         "where the old key named two roll calls); 1,808 of 1,813 relabelled or kept")

    def test_declines_real_lines_of_each_action(self):
        import fetch
        raw, _ = self.real_nj_222()
        night = "2026-12-16T00:43:28Z"
        m = "2027-01-05-vote-keys-4765fba.jsonl"
        vk = fetch.pending_renames(raw, {m: self.jsonl([self.NJ_222_RELABELLED, self.NJ_222_DECLINED_LINE, self.NJ_222_KEPT])})
        # A1008 relabelled; A4071 upper's dated candidate declined and the _2 kept: the group is a person's, once
        self.assertEqual((sum(vk["pending"][night].values()), vk["person"], vk["done"], vk["kept"]),
                         (1810, {night: {"ambiguous": 1}}, 2, 1))
        # A reason on a relabelled line isn't read; a kept line needs one
        vk = fetch.pending_renames(raw, {m: self.jsonl([{**self.NJ_222_RELABELLED, "reason": "Not A Code!"}])})
        self.assertEqual(vk["done"], 1)
        for bad, why in (({k: v for k, v in self.NJ_222_KEPT.items() if k != "reason"}, "kept with no readable reason (`None`)"),
                         ({**self.NJ_222_KEPT, "reason": "person separate"}, "kept with no readable reason (`'person separate'`)")):
            with self.assertRaises(ValueError) as e:
                fetch.pending_renames(raw, {m: self.jsonl([bad])})
            self.assertIn(f".windycivi/relabels/{m} line 1: {why}", str(e.exception))

    def test_declines_a_persons_relabel_with_extra_fields_reads_as_relabelled(self):
        # #688's person decisions: a relabelled line may carry decided_by, superseded_lines, superseded_reason and a
        # reason (here one that isn't a code): all ignored
        import fetch
        raw, lines = self.real_nj_222()
        by = {(e["path"], e["old_key"], e["new_key"]): e for e in lines}
        a4071 = by[("country:us/state:nj/sessions/222/bills/A4071", "A4071_lower_MOTION_TAB_MOTION",
                    "A4071_lower_MOTION_TAB_MOTION_2026-03-23")]
        line = {**self.relabelled(a4071), "decided_by": "person", "superseded_lines": [4],
                "superseded_reason": "glued_two_roll_calls", "reason": "a person split the glued roll calls"}
        vk = fetch.pending_renames(raw, {"2027-01-05-vote-keys-4765fba.jsonl": self.jsonl([line])})
        self.assertEqual((vk["done"], vk["kept"], vk["person"]), (1, 0, {"2026-12-16T00:43:28Z": {"ambiguous": 2}}))

    def test_declines_a_kept_triple_not_in_the_renames_file_is_ignored(self):
        # NJ's old_key_two_ids cases: a person keeps (K, D2), where D2 is a separate roll call and (K, D2) was never
        # a likely rename: not counted in "N of M", no error
        import fetch
        raw, lines = self.real_nj_222()
        k = ("country:us/state:nj/sessions/222/bills/S420", "S420_upper_RECONSIDER", "S420_upper_RECONSIDER_2026-03-23_2")
        self.assertNotIn(k, {(e["path"], e["old_key"], e["new_key"]) for e in lines})
        line = {"path": k[0], "old_key": k[1], "new_key": k[2], "action": "kept", "reason": "person_separate",
                "note": "a separate roll call", "commit_before": "4765fba"}
        vk = fetch.pending_renames(raw, {"2027-01-05-vote-keys-4765fba.jsonl": self.jsonl([line])})
        self.assertEqual((vk["pairs"], vk["done"], vk["kept"], sum(vk["pending"]["2026-12-16T00:43:28Z"].values())),
                         (1813, 0, 0, 1811))

    def test_declines_a4071_upper_kept_and_declined_is_a_persons(self):
        """#688's real case: both A4071 upper candidates declined as ambiguous in the first manifest; in a later one the
        _2 candidate is kept and the dated one declined again (old_key_two_ids). Not every candidate is done: the
        group is a person's, under its open candidate's latest reason."""
        import fetch
        raw, lines = self.real_nj_222()
        night = "2026-12-16T00:43:28Z"
        first = self.nj_222_relabel(lines)
        dated = self.NJ_222_DECLINED_LINE
        later = [{**self.NJ_222_KEPT, "commit_before": "9f0e1d2"},
                 {**dated, "reason": "old_key_two_ids", "note": "the old key named two roll calls", "commit_before": "9f0e1d2"}]
        manifests = {"2027-01-05-vote-keys-4765fba.jsonl": self.jsonl(first), "2027-01-08-vote-keys-9f0e1d2.jsonl": self.jsonl(later)}
        vk = fetch.pending_renames(raw, manifests)
        self.assertEqual((vk["pending"], vk["person"], vk["done"], vk["kept"]),
                         ({}, {night: {"old_key_two_ids": 6}}, 1807, 1))
        # The file order doesn't matter: a kept line is done even before the declined line for it
        vk2 = fetch.pending_renames(raw, {"2027-01-05-vote-keys-4765fba.jsonl": self.jsonl(later + first)})
        self.assertEqual((vk2["person"], vk2["kept"]), ({night: {"old_key_two_ids": 5, "ambiguous": 1}}, 1))
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        self.assertEqual(rep["new_items"][0]["what"], "NJ 222: 6 likely vote-key renames for a person to decide (6 "
                         "where the old key named two roll calls); 1,807 of 1,813 relabelled or kept")

    def test_declines_declined_then_relabelled_later_clears(self):
        plain = [self.pair(n) for n in range(3)]
        first = {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl([self.relabelled(plain[0]), self.relabelled(plain[1]),
                                                                   self.declined(plain[2], "old_key_returned")])}
        vk1, errors, _ = self.fetched(self.jsonl(plain), first)
        self.assertEqual((vk1["pending"], vk1["person"], vk1["done"], errors),
                         ({}, {self.NIGHT: {"old_key_returned": 1}}, 2, []))
        s1, rep1 = audit([self.nj(vk1, runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        self.assertEqual(rep1["new_items"][0]["what"], "NJ 222: 1 likely vote-key rename for a person to decide (1 "
                         "where the old key came back after the rename); 2 of 3 relabelled")
        # A later run relabels it: a relabelled line beats an earlier decline
        later = dict(first, **{"2027-01-09-vote-keys-def5678.jsonl": self.jsonl([self.relabelled(plain[2])])})
        vk2, _, _ = self.fetched(self.jsonl(plain), later)
        self.assertEqual((vk2["pending"], vk2["person"], vk2["done"]), ({}, {}, 3))
        s2, rep2 = audit([self.nj(vk2, runs_end="2026-12-17T05:00:00", days=5)], now=at("2026-12-17T20:00:00"), state=s1)
        self.assertEqual((s2["items"], [c["kind"] for c in rep2["cleared_today"]]), ({}, ["vote_key_person"]))

    def test_declines_pending_and_declined_together(self):
        plain = [self.pair(n) for n in range(4)]
        m = {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl([self.declined(plain[0], "chain"),
                                                               self.declined(plain[1], "twins")])}  # another reason: allowed
        vk, _, _ = self.fetched(self.jsonl(plain), m)
        self.assertEqual((vk["pending"], vk["person"]), ({self.NIGHT: {"added_day": 2}},
                                                         {self.NIGHT: {"chain": 1, "twins": 1}}))
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        # The relabel OK is for the 2 pending only; the 2 declined are named apart
        self.assertEqual(rep["new_items"][0]["what"], "NJ 222: 2 likely vote-key renames (the same vote logged again "
                         "under a new key, so readers read it twice); a relabel OK is waiting; 2 more for a person to "
                         "decide (1 where the key was renamed again; 1 where another pair has the same old or new key)")

    def test_declines_bad_action_or_reason_is_named_and_keeps_the_item(self):
        p = self.pair(1)
        base = {k: p[k] for k in ("path", "old_key", "new_key")}
        cases = [({**base}, "line 1: no action"),  # a manifest without "action" (#688 before declines) is an error
                 ({**base, "action": "skipped"}, "line 1: unknown action `'skipped'`"),
                 ({**base, "action": "Kept"}, "line 1: unknown action `'Kept'`"),
                 ({**base, "action": 3}, "line 1: no action"),
                 ({**base, "action": "declined"}, "line 1: declined with no readable reason (`None`)"),
                 ({**base, "action": "declined", "reason": "the old id also holds another key"},
                  "line 1: declined with no readable reason (`'the old id also holds"),
                 ({**base, "action": "declined", "reason": "@someone"}, "declined with no readable reason (`'@someone'`)")]
        for line, why in cases:
            vk, errors, _ = self.fetched(self.jsonl([p]), {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl([line])})
            self.assertIsNone(vk, why)
            self.assertEqual(len(errors), 1, why)
            self.assertIn(why, errors[0])
        s1, _ = audit([self.nj({"pending": {self.NIGHT: {"added_day": 1}}, "person": {}, "pairs": 1, "done": 0},
                               runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        s2, rep = audit([self.nj(None, runs_end="2026-12-17T05:00:00", days=5, errors=errors)],
                        now=at("2026-12-17T20:00:00"), state=s1)
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["vote_keys:org/nj-222-scraper"], []))
        self.assertIn(f"NJ 222: {errors[0]}", rep["unreadable"])

    def test_review_689_a_file_or_repo_over_the_size_limit_is_named_and_not_read(self):
        import fetch
        from unittest import mock
        p = self.pair(1)
        m1, m2 = "2027-01-05-vote-keys-abc1234.jsonl", "2027-01-06-vote-keys-def5678.jsonl"
        renames = self.jsonl([p])
        # Every read asks github_api.raw for at most MAX_FILE_BYTES
        self.fetched(renames, {m1: self.jsonl([self.relabelled(p)])})
        self.assertEqual(self._limits, [fetch.MAX_FILE_BYTES] * 2)
        # A manifest listed over the file limit: refused from the listing, before any manifest is read
        big = [{"name": m1, "type": "file", "size": fetch.MAX_FILE_BYTES + 1}]
        vk, errors, calls = self.fetched(renames, {m1: ""}, listing=big)
        self.assertEqual((vk, len(calls)), (None, 2))
        self.assertIn(f".windycivi/relabels/{m1} is {fetch.MAX_FILE_BYTES + 1:,} bytes (over 20,971,520): not read",
                      errors[0])
        # Listed together over the repo limit (each under the file limit): refused, none read
        half = [{"name": n, "type": "file", "size": fetch.MAX_FILE_BYTES} for n in (m1, m2)] + [
            {"name": "2027-01-07-vote-keys-0a1b2c3.jsonl", "type": "file", "size": fetch.MAX_FILE_BYTES}]
        vk, errors, calls = self.fetched(renames, {m1: "", m2: ""}, listing=half)
        self.assertEqual((vk, len(calls)), (None, 2))
        self.assertIn("the renames file and manifests are over 52,428,800 bytes: not read", errors[0])
        # A read that comes back longer than the limit (a listing without sizes): refused after the read
        with mock.patch.object(fetch, "MAX_FILE_BYTES", 100):
            vk, errors, _ = self.fetched("\n" * 50, {m1: " " * 101}, listing=[{"name": m1, "type": "file"}])
            self.assertIsNone(vk)
            self.assertIn(f".windycivi/relabels/{m1} is 101 bytes (over 100): not read", errors[0])
            # The renames file itself over the limit
            vk, errors, calls = self.fetched("\n" * 101)
            self.assertEqual((vk, len(calls)), (None, 1))
            self.assertIn(".windycivi/vote_key_renames.jsonl is 101 bytes (over 100): not read", errors[0])
        # Read together over the repo limit, though the listing said less
        with mock.patch.object(fetch, "MAX_FILE_BYTES", 100), mock.patch.object(fetch, "MAX_REPO_BYTES", 150):
            vk, errors, _ = self.fetched("\n" * 60, {m1: "\n" * 60, m2: "\n" * 60},
                                         listing=[{"name": n, "type": "file", "size": 1} for n in (m1, m2)])
            self.assertIsNone(vk)
            self.assertIn("the renames file and manifests are over 150 bytes: not read", errors[0])
            # At the limits exactly: read
            vk, errors, _ = self.fetched("\n" * 50, {m1: "\n" * 50, m2: "\n" * 50})
            self.assertEqual((vk["pairs"], vk["manifests"], errors), (0, 2, []))

    def test_review_689_github_raw_stops_reading_past_max_bytes(self):
        import github_api
        from unittest import mock

        class Answer:
            def __init__(self, body, length=None):
                self.body, self.status, self.read_sizes = body, 200, []
                self.headers = {"Content-Length": str(length)} if length is not None else {}

            def __enter__(self):
                return self

            def __exit__(self, *a):
                return False

            def read(self, n=-1):
                self.read_sizes.append(n)
                return self.body if n < 0 else self.body[:n]

        def opened(answer):
            return mock.patch("urllib.request.build_opener",
                              return_value=mock.Mock(open=mock.Mock(return_value=answer)))
        gh = github_api.GitHub(token=None)
        told = Answer(b"x" * 11, length=11)  # refused from Content-Length, nothing read
        with opened(told), self.assertRaisesRegex(ValueError, r"^11 bytes \(over 10\): not read$"):
            gh.raw("o/r", "f.jsonl", max_bytes=10)
        self.assertEqual(told.read_sizes, [])
        untold = Answer(b"x" * 5000)  # no length: at most max_bytes + 1 read
        with opened(untold), self.assertRaisesRegex(ValueError, r"^over 10 bytes: not read$"):
            gh.raw("o/r", "f.jsonl", max_bytes=10)
        self.assertEqual(untold.read_sizes, [11])
        with opened(Answer(b"x" * 10, length=10)):
            self.assertEqual(gh.raw("o/r", "f.jsonl", max_bytes=10), "x" * 10)
        with opened(Answer(b"x" * 5000)):
            self.assertEqual(gh.raw("o/r", "f.jsonl"), "x" * 5000)  # no limit: as before

    def test_review_689_reasons_are_capped_and_unknown_codes_shown_as_written(self):
        codes = {"chain": 7, "twins": 6, "old_key_returned": 5, "no_such_bill": 4, "readers_count": 3,
                 "key_missing": 2, "brand_new_code": 1}
        vk = {"pending": {}, "person": {self.NIGHT: codes}, "groups": {}, "largest_group": 0, "pairs": 40, "done": 12,
              "kept": 0, "manifests": 1}
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        self.assertEqual(rep["new_items"][0]["what"], "NJ 222: 28 likely vote-key renames for a person to decide (7 "
                         "where the key was renamed again; 6 where another pair has the same old or new key; 5 where "
                         "the old key came back after the rename; 4 where the bill isn't in the repo; 3 where the "
                         "bill's vote count wouldn't drop by exactly one per pair; and 2 other reasons); 12 of 40 "
                         "relabelled")
        vk = {"pending": {}, "person": {self.NIGHT: {"brand_new_code": 1}}, "groups": {}, "largest_group": 0,
              "pairs": 1, "done": 0, "kept": 0, "manifests": 1}
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        self.assertEqual(rep["new_items"][0]["what"], "NJ 222: 1 likely vote-key rename for a person to decide (1 "
                         "with reason `brand_new_code`)")  # nothing done yet: no "0 of 1"
        # Every code #688 writes (its REASONS at 70ab3d4) has words of its own; none falls back to the code
        import judge
        self.assertEqual(set(judge.DECLINE_WORDS) | {"ambiguous"}, set(self.REASONS_688))

    def test_review_689_misnamed_files_are_capped_at_five(self):
        import fetch
        p = self.pair(1)
        m = {f"relabel-{n}.jsonl": "" for n in range(7)}
        r_errors = [e for e in self.fetched_errors(self.jsonl([p]), m) if e.startswith(fetch.RELABELS_NOTE)]
        self.assertEqual(r_errors, ["vote-key relabels: " + ", ".join(
            f".windycivi/relabels/`'relabel-{n}.jsonl'`" for n in range(5)) + " and 2 more not read (a manifest is "
            "named <YYYY-MM-DD>-vote-keys-<commit7>.jsonl), so they relabel nothing"])

    def test_review_689_every_pair_declined_links_to_the_declined_lines(self):
        p = self.pair(1)
        vk, _, _ = self.fetched(self.jsonl([p]), {"2027-01-05-vote-keys-abc1234.jsonl": self.jsonl(
            [self.declined(p, "old_key_returned")])})
        self.assertEqual((vk["done"], vk["manifests"]), (0, 1))
        _, rep = audit([self.nj(vk, runs_end="2026-12-17T05:00:00")], now=at("2026-12-17T20:00:00"))
        item = rep["new_items"][0]
        self.assertEqual((item["what"], item["evidence"], item["check"]),
                         ("NJ 222: 1 likely vote-key rename for a person to decide (1 where the old key came back after "
                          "the rename)", "https://github.com/data/nj-222/tree/HEAD/.windycivi/relabels",
                          "in data/nj-222, each declined line in .windycivi/relabels/ (with its `reason`): decide whether "
                          "old and new key are one roll call; a later manifest lists each as relabelled or kept"))

    def test_new_pairs_give_one_line_per_repo(self):
        end = "2026-12-17T05:00:00"
        pending = {"2026-12-16T05:40:00Z": {"added_day": 10}, "2026-12-17T10:10:00Z": {"added_day": 2}}
        nj = self.nj({"pending": pending, "pairs": 12, "done": 0}, runs_end=end)
        pr = repo("PR 2025-2028", daily(50, 4, lambda k: fresh(), end=end), session="2025-2028", state="pr",
                  vote_key_renames={"pending": {"2026-12-09T06:00:00Z": {"added_part": 2565}}, "pairs": 2565,
                                    "done": 0})
        oh = repo("OH 136", daily(90, 4, lambda k: fresh(), end=end), session="136", state="oh")
        _, rep = audit([nj, pr, oh], now=at("2026-12-17T20:00:00"))
        self.assertEqual([(it["name"], it["kind"], it["count"], it["since"]) for it in rep["new_items"]],
                         [("NJ 222", "vote_key_renames", 12, "2026-12-16T05:40:00Z"),
                          ("PR 2025-2028", "vote_key_renames", 2565, "2026-12-09T06:00:00Z")])
        text = render.needs_you(rep)
        self.assertIn("- **NJ 222: 12 likely vote-key renames (the same vote logged again under a new key, so readers "
                      "read it twice); a relabel OK is waiting** (since 2026-12-16)", text)
        self.assertIn("- **PR 2025-2028: 2,565 likely vote-key renames", text)
        self.assertIn("Evidence: https://github.com/data/nj-222/blob/HEAD/.windycivi/vote_key_renames.jsonl", text)
        self.assertIn("(`added_day`: old_key → new_key, one roll call) that no manifest in .windycivi/relabels/ lists; "
                      "the one-time relabel of data/nj-222 fixes them, on Tamara's OK.", text)

    def test_same_pairs_next_night_nothing_new_partial_relabel_lowers_all_clears_back(self):
        vk = {"pending": {self.NIGHT: {"added_day": 12}}, "pairs": 12, "done": 0}
        s1, rep1 = audit([self.nj(vk, runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        self.assertEqual(len(rep1["new_items"]), 1)
        # The same pairs the next night: the same open item, nothing posted
        s2, rep2 = audit([self.nj(vk, runs_end="2026-12-17T05:00:00", days=5)], now=at("2026-12-17T20:00:00"), state=s1)
        self.assertEqual((rep2["new_items"], rep2["back_items"]), ([], []))
        self.assertIsNone(render.needs_you(rep2))
        # A manifest covers 5: the count goes down, still the same item
        part = {"pending": {self.NIGHT: {"added_day": 7}}, "pairs": 12, "done": 5}
        s3, rep3 = audit([self.nj(part, runs_end="2026-12-18T05:00:00", days=6)], now=at("2026-12-18T20:00:00"), state=s2)
        it = s3["items"]["vote_keys:org/nj-222-scraper"]
        self.assertEqual((it["count"], rep3["new_items"]), (7, []))
        self.assertIn("NJ 222: 7 likely vote-key renames (the same vote logged again under a new key, so readers read it "
                      "twice); 5 of 12 relabelled; a relabel OK is waiting", it["what"])
        # Every pair relabelled: it clears, in the daily log only
        done = {"pending": {}, "pairs": 12, "done": 12}
        s4, rep4 = audit([self.nj(done, runs_end="2026-12-19T05:00:00", days=7)], now=at("2026-12-19T20:00:00"), state=s3)
        self.assertEqual(s4["items"], {})
        self.assertEqual([c["kind"] for c in rep4["cleared_today"]], ["vote_key_renames"])
        self.assertIsNone(render.needs_you(rep4))
        # New pairs the next night: the same problem back within 2 runs, posted as "Back"
        more = {"pending": {"2026-12-20T05:40:00Z": {"added_day": 3}}, "pairs": 15, "done": 12}
        s5, rep5 = audit([self.nj(more, runs_end="2026-12-20T05:00:00", days=8)], now=at("2026-12-20T20:00:00"), state=s4)
        self.assertEqual(rep5["new_items"], [])
        self.assertIn("- Back: **NJ 222: 3 likely vote-key renames", render.needs_you(rep5))

    def test_a_malformed_file_keeps_its_item(self):
        vk = {"pending": {self.NIGHT: {"added_day": 1}}, "pairs": 1, "done": 0}
        s1, _ = audit([self.nj(vk, runs_end="2026-12-16T05:00:00")], now=at("2026-12-16T20:00:00"))
        why = "vote-key renames: .windycivi/vote_key_renames.jsonl line 2: not JSON (Expecting value)"
        broken = self.nj(None, runs_end="2026-12-17T05:00:00", days=5, errors=[why])
        s2, rep = audit([broken], now=at("2026-12-17T20:00:00"), state=s1)
        self.assertIn(f"NJ 222: {why}", rep["unreadable"])
        self.assertIn("**Couldn't read:** NJ 222: vote-key renames:", render.daily_log(rep))
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["vote_keys:org/nj-222-scraper"], []))
        _, rep = audit([broken], now=at("2026-12-17T20:00:00"))  # with no item open: none opened
        self.assertEqual(rep["new_items"], [])


class VoteKeyReturns(unittest.TestCase):
    """An old vote key that came back after the relabel (format, #699 at 548c389, BillGuards' RETURNS_FILE): a line in
    the data repo's .windycivi/vote_key_returns.jsonl that no relabelled or kept manifest line for the same (path,
    old_key, new_key), marked "settles_return": true, with the return's night or later, settles (agreed with format
    fixes, 2027-01-01). One Needs-you line per repo while any key is open."""
    # A real line, as Pipeline gave it (keys sorted)
    REAL = {"bill": "S1270", "id": "20260624T040000Z.vote_event.pass.upper~519077d8",
            "new_key": "S1270_upper_SBA_2026-06-24", "night": "2027-01-06T10:00:00Z", "old_key": "S1270_upper_SBA",
            "path": "country:us/state:nj/sessions/222/bills/S1270", "session": "222", "state": "nj",
            "vote": "identical"}
    NIGHT = REAL["night"]
    M1 = "2027-01-07-vote-keys-abc1234.jsonl"

    def setUp(self):
        self.vk = VoteKeyRenames()

    @staticmethod
    def ret(n, night=NIGHT, vote="identical", **kw):
        e = {"bill": f"S{n}", "id": f"ocd-vote/{n}~1", "new_key": f"S{n}_SBA_2026-06-24", "night": night,
             "old_key": f"S{n}_SBA", "path": f"country:us/state:nj/sessions/222/bills/S{n}", "session": "222",
             "state": "nj", "vote": vote}
        e.update(kw)
        return e

    @staticmethod
    def settle(ret, action="relabelled", night=None, **kw):
        # A manifest line for the return's triple, as the stacked tool on #693 writes it (the return's night, marked)
        e = {**{k: ret[k] for k in ("path", "old_key", "new_key")}, "action": action, "settles_return": True,
             **({"reason": "person_separate"} if action in ("kept", "declined") else {}),
             "rule": "added_day", "vote": "identical", "night": ret["night"] if night is None else night,
             "commit_before": "abc1234"}
        e.update(kw)
        return e

    def read(self, returns, manifests=None, renames=None):
        import fetch
        self.vk.fetched(renames, manifests, returns=returns)
        return self.vk._returns, [e for e in self.vk._last if e.startswith(fetch.RETURNS_READ)]

    def nj(self, vr, runs_end="2027-01-06T05:00:00", days=4, **kw):
        return repo("NJ 222", daily(1, days, lambda k: fresh(), end=runs_end), session="222", state="nj",
                    vote_key_returns=vr, **kw)

    def test_the_real_line_is_open_until_settled(self):
        vr, errors = self.read(self.vk.jsonl([self.REAL]))
        self.assertEqual((vr, errors), ({"open": {"identical": 1}, "since": self.NIGHT, "examples": [
            {"bill": "S1270", "old_key": "S1270_upper_SBA", "new_key": "S1270_upper_SBA_2026-06-24",
             "vote": "identical", "night": self.NIGHT, "nights": 1}], "keys": 1, "returns": 1, "settled": 0}, []))
        _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        item = rep["new_items"][0]
        self.assertEqual((item["kind"], item["what"], item["since"], item["evidence"]),
                         ("vote_key_returns", "NJ 222: 1 old vote key came back after the relabel, for a person to "
                          "decide (1 the same vote)", self.NIGHT,
                          "https://github.com/data/nj-222/blob/HEAD/.windycivi/vote_key_returns.jsonl"))
        self.assertIn("e.g. `'S1270'`: `'S1270_upper_SBA'` → `'S1270_upper_SBA_2026-06-24'` (the same vote, "
                      "2027-01-06T10:00:00Z): decide whether it's the relabelled roll call logged again or a roll call of its "
                      "own", item["check"])
        self.assertIn("NJ 222: 1 old vote key came back after the relabel", render.needs_you(rep))
        self.assertNotIn("relabel OK", item["what"] + item["check"])  # a person decides; no relabel OK is asked

    def test_settled_by_a_relabelled_or_kept_line_with_the_returns_night_or_later(self):
        r = self.REAL
        cases = [([self.settle(r)], 0),  # the same night: settled
                 ([self.settle(r, night="2027-01-07T10:00:00Z")], 0),  # later: settled
                 ([self.settle(r, action="kept")], 0),
                 ([self.settle(r, night="2026-12-16T00:43:28Z")], 1),  # the relabel's own line (earlier): open
                 ([self.settle(r, night="2027-01-06T09:59:59Z")], 1),  # a second earlier: open
                 ([self.settle(r, action="declined")], 1),  # declined settles nothing
                 ([{k: v for k, v in self.settle(r).items() if k != "night"}], 1),  # no night: nothing
                 ([self.settle(r, night="last week")], 1),
                 ([self.settle(r, night="2026-12-16T00:43:28Z"), self.settle(r)], 0),  # the later line settles
                 # Only a line marked "settles_return": true (JSON true) settles: the relabel's own lines never do,
                 # even with a later night (a return's night is a scrape's commit time, which needn't come after)
                 ([self.vk.relabelled(dict(self.vk.pair(1), **{k: r[k] for k in ("path", "old_key", "new_key")},
                                           night="2027-01-08T10:00:00Z"))], 1),
                 ([{k: v for k, v in self.settle(r).items() if k != "settles_return"}], 1),
                 ([self.settle(r, settles_return="true")], 1),
                 ([self.settle(r, settles_return=1)], 1),
                 ([self.settle(r, settles_return=False)], 1)]
        for lines, still in cases:
            vr, errors = self.read(self.vk.jsonl([r]), {self.M1: self.vk.jsonl(lines)})
            self.assertEqual((sum(vr["open"].values()), vr["settled"], errors), (still, 1 - still, []), lines)
        # The same keys back again after a settled return: the later return is open
        again = dict(r, night="2027-01-09T10:00:00Z")
        vr, _ = self.read(self.vk.jsonl([r, again]), {self.M1: self.vk.jsonl([self.settle(r)])})
        self.assertEqual((vr["open"], vr["since"], vr["returns"], vr["settled"]),
                         ({"identical": 1}, "2027-01-09T10:00:00Z", 2, 1))

    def test_a_return_after_a_settle_is_settled_only_by_its_own_settles_after(self):
        # The writer notes a return again, with after_settle, when an old scrape is formatted after its settle
        # (agreed with format fixes, 2027-01-01: "settles_after: exact match")
        a, b = "2027-01-05-vote-keys-e8d5347.jsonl", "2027-01-06-vote-keys-0a1b2c3.jsonl"
        r = dict(self.REAL, after_settle=a)
        cases = [([self.settle(r)], 1),  # a plain settling line: open
                 ([self.settle(r, settles_after=a)], 0),  # the same line with settles_after == A: settled
                 ([self.settle(r, settles_after=b)], 1),  # another manifest's name: open
                 ([self.settle(r, settles_after=a, night="2027-01-05T10:00:00Z")], 1),  # earlier night: open
                 ([self.settle(r, settles_after=a, settles_return=False)], 1),
                 ([self.settle(r, settles_after=a, action="declined")], 1)]
        for lines, still in cases:
            vr, errors = self.read(self.vk.jsonl([r]), {self.M1: self.vk.jsonl(lines)})
            self.assertEqual((sum(vr["open"].values()), vr["settled"], errors), (still, 1 - still, []), lines)
        # A settles_after line doesn't settle a plain return; one that isn't a string settles nothing
        for after in (a, None, 1, [a]):
            vr, _ = self.read(self.vk.jsonl([self.REAL]), {self.M1: self.vk.jsonl([self.settle(self.REAL, settles_after=after)])})
            self.assertEqual(vr["open"], {"identical": 1}, after)
        # The same (path, old, new, night) with and without after_settle: two returns, one key
        vr, _ = self.read(self.vk.jsonl([self.REAL, r, r]))
        self.assertEqual((vr["returns"], vr["keys"], vr["open"], vr["examples"][0]["nights"]),
                         (2, 1, {"identical": 1}, 2))
        self.assertEqual(vr["examples"][0]["after_settle"], a)  # the later of the two, by after_settle
        vr, _ = self.read(self.vk.jsonl([self.REAL, r]), {self.M1: self.vk.jsonl([self.settle(self.REAL)])})
        self.assertEqual((vr["keys"], vr["settled"], vr["examples"][0]["after_settle"]), (1, 1, a))
        _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        self.assertIn("(the same vote, 2027-01-06T10:00:00Z, again after the settle in "
                      "`'2027-01-05-vote-keys-e8d5347.jsonl'`)", rep["new_items"][0]["check"])
        vr, _ = self.read(self.vk.jsonl([self.REAL, r]), {self.M1: self.vk.jsonl(
            [self.settle(self.REAL), self.settle(r, settles_after=a)])})
        self.assertEqual((vr["open"], vr["settled"]), ({}, 2))

    def test_a_bad_after_settle_is_named_and_keeps_the_item(self):
        for after, shown in (("relabel-nj.jsonl", "`'relabel-nj.jsonl'`"), ("", "`''`"), (None, "`None`"),
                             (7, "`7`"), (["2027-01-05-vote-keys-e8d5347.jsonl"], "`['2027-01-05-vote-keys-e8d5347.jsonl']`"),
                             ("@someone", "`'@someone'`")):
            vr, errors = self.read(self.vk.jsonl([self.REAL, dict(self.REAL, after_settle=after)]))
            self.assertIsNone(vr, after)
            self.assertEqual(errors, [f"vote-key returns: .windycivi/vote_key_returns.jsonl line 2: after_settle isn't "
                                      f"a manifest's name ({shown})"], after)

    def test_a_key_relabelled_twice_is_settled_only_by_its_own_triple(self):
        # K → N → M: the return names M, and only a (path, K, M) line with its night or later settles it
        k, n, m = "S5_SBA", "S5_SBA_2026-06-24", "S5_SBA_2026-06-24_2"
        ret = self.ret(5, old_key=k, new_key=m)
        late = "2027-01-08T10:00:00Z"
        chain = [self.settle(ret, new_key=n, night=late), self.settle(ret, old_key=n, new_key=m, night=late)]
        vr, errors = self.read(self.vk.jsonl([ret]), {self.M1: self.vk.jsonl(chain)})
        self.assertEqual((vr["open"], errors), ({"identical": 1}, []))
        early = chain + [self.settle(ret, night="2026-12-16T00:43:28Z")]
        vr, _ = self.read(self.vk.jsonl([ret]), {self.M1: self.vk.jsonl(early)})
        self.assertEqual(vr["open"], {"identical": 1})  # its own triple, but earlier: open
        vr, _ = self.read(self.vk.jsonl([ret]), {self.M1: self.vk.jsonl(chain + [self.settle(ret)])})
        self.assertEqual((vr["open"], vr["settled"]), ({}, 1))

    def test_one_key_back_on_two_nights_counts_once(self):
        first, later = self.ret(1, vote="differs"), self.ret(1, night="2027-01-09T10:00:00Z", vote="identical")
        vr, _ = self.read(self.vk.jsonl([later, first, self.REAL]))
        self.assertEqual((vr["open"], vr["keys"], vr["returns"], vr["since"]),
                         ({"identical": 1, "differs": 1}, 2, 3, self.NIGHT))  # S1's earlier "differs" counts
        self.assertEqual(vr["examples"][0], {"bill": "S1", "old_key": "S1_SBA", "new_key": "S1_SBA_2026-06-24",
                                             "vote": "differs", "night": "2027-01-09T10:00:00Z", "nights": 2})
        _, rep = audit([self.nj(vr, runs_end="2027-01-09T05:00:00")], now=at("2027-01-09T20:00:00"))
        item = rep["new_items"][0]
        self.assertEqual(item["what"], "NJ 222: 2 old vote keys came back after the relabel, for a person to decide "
                         "(1 the same vote, 1 different)")
        self.assertIn("`'S1'`: `'S1_SBA'` → `'S1_SBA_2026-06-24'` (different, last 2027-01-09T10:00:00Z, 2 "
                      "nights)", item["check"])
        # The first night settled: the key is open for its later night only
        vr, _ = self.read(self.vk.jsonl([first, later]), {self.M1: self.vk.jsonl([self.settle(first)])})
        self.assertEqual((vr["open"], vr["since"], vr["examples"][0]["nights"], vr["settled"]),
                         ({"identical": 1}, "2027-01-09T10:00:00Z", 1, 1))

    def test_a_key_is_the_same_vote_only_when_every_open_return_is(self):
        # #702 at 3543453 relabels a key again only when every return since its last settle was identical (Sartaj's
        # automatic review of #702: 5 nj-222 keys were shown as "identical" by their latest night alone)
        n1, n2 = self.NIGHT, "2027-01-08T10:00:00Z"
        first, later = self.ret(1, vote="differs"), self.ret(1, night=n2, vote="identical")
        vr, _ = self.read(self.vk.jsonl([first, later]))  # unsettled: night 1's differs counts
        self.assertEqual((vr["open"], vr["examples"][0]["vote"], vr["keys"]), ({"differs": 1}, "differs", 1))
        # A settle between the two nights: only night 2 is open, so the key is the same vote
        between = {self.M1: self.vk.jsonl([self.settle(first, night="2027-01-07T10:00:00Z")])}
        vr, _ = self.read(self.vk.jsonl([first, later]), between)
        self.assertEqual((vr["open"], vr["examples"][0]["vote"], vr["settled"]), ({"identical": 1}, "identical", 1))
        # Any open differs wins over no_line, which wins over identical; every after_settle of the key counts too
        cases = [(["identical", "no_line"], "no_line"), (["no_line", "differs", "identical"], "differs"),
                 (["identical", "identical"], "identical"), (["no_line"], "no_line")]
        for votes, label in cases:
            lines = [self.ret(1, night=f"2027-01-0{i + 6}T10:00:00Z", vote=v) for i, v in enumerate(votes)]
            vr, _ = self.read(self.vk.jsonl(lines))
            self.assertEqual(vr["open"], {label: 1}, votes)
        a = "2027-01-05-vote-keys-e8d5347.jsonl"
        vr, _ = self.read(self.vk.jsonl([self.ret(1, vote="differs"), self.ret(1, vote="identical", after_settle=a)]))
        self.assertEqual((vr["open"], vr["returns"]), ({"differs": 1}, 2))
        # Settling isn't changed: each return is settled by its own line as before
        vr, _ = self.read(self.vk.jsonl([first, later]), {self.M1: self.vk.jsonl([self.settle(later)])})
        self.assertEqual((vr["open"], vr["settled"]), ({}, 2))

    def test_a_different_key_adds_the_corrected_later_note(self):
        # #702 reports a "differs" return that's the same vote as an earlier version of the new key (corrected after
        # the return): keeping it would record the vote twice. The check says so only while a "different" is open.
        note = ("A \"different\" can also be the same vote as an earlier version of the new key's roll call (it was "
                "corrected later): before keeping one, compare it with the new key's earlier lines in the bill's vote "
                "log, as keeping the same vote records it twice")
        for votes, shown in ((["identical"], False), (["no_line"], False), (["identical", "no_line"], False),
                             (["differs"], True), (["identical", "differs"], True)):
            vr, _ = self.read(self.vk.jsonl([self.ret(n, vote=v) for n, v in enumerate(votes)]))
            _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
            check = rep["new_items"][0]["check"]
            self.assertEqual(note in check, shown, votes)
            if shown:
                self.assertTrue(check.endswith("that manifest's name). " + note), check)
        # A key back as differs, then identical, is "different" (every open return counts): the note shows
        vr, _ = self.read(self.vk.jsonl([self.ret(1, vote="differs"), self.ret(1, night="2027-01-06T11:00:00Z")]))
        _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        self.assertIn(note, rep["new_items"][0]["check"])

    def test_counts_by_vote_in_plain_words_at_most_five_examples_values_in_code(self):
        lines = ([self.ret(n) for n in range(4)] + [self.ret(n, vote="differs") for n in range(4, 6)]
                 + [self.ret(6, vote="no_line")])
        vr, _ = self.read(self.vk.jsonl(lines + lines[:2]))  # the same return twice counts once
        self.assertEqual((vr["open"], vr["keys"], vr["returns"], len(vr["examples"])),
                         ({"identical": 4, "differs": 2, "no_line": 1}, 7, 7, 5))
        _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        item = rep["new_items"][0]
        self.assertEqual(item["what"], "NJ 222: 7 old vote keys came back after the relabel, for a person to decide "
                         "(4 the same vote, 2 different, 1 nothing under the new key to compare)")
        self.assertEqual(item["check"].count(" → "), 6)  # 5 examples, and the file's "old_key → new_key"
        self.assertIn(" and 2 more: decide", item["check"])
        import re
        odd = [self.ret(6, vote="no_line", old_key="@someone [x](http://e) `k`", bill="<b>")]
        vr, _ = self.read(self.vk.jsonl(odd))
        _, rep = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        posted = render.needs_you(rep)
        self.assertIn("`'@someone [x](http://e) k'`", posted)
        self.assertNotIn("@", re.sub(r"`[^`]*`", "", posted))

    def test_clears_when_every_return_is_settled(self):
        lines = self.vk.jsonl([self.REAL, self.ret(1)])
        vr, _ = self.read(lines)
        s1, _ = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        self.assertEqual(list(s1["items"]), ["vote_key_returns:org/nj-222-scraper"])
        part, _ = self.read(lines, {self.M1: self.vk.jsonl([self.settle(self.REAL)])})
        s2, rep2 = audit([self.nj(part, runs_end="2027-01-07T05:00:00", days=5)], now=at("2027-01-07T20:00:00"), state=s1)
        it = s2["items"]["vote_key_returns:org/nj-222-scraper"]
        self.assertEqual((it["count"], it["since"], rep2["new_items"]), (1, self.NIGHT, []))  # its first start kept
        both = {self.M1: self.vk.jsonl([self.settle(self.REAL), self.settle(self.ret(1), action="kept")])}
        done, _ = self.read(lines, both)
        s3, rep3 = audit([self.nj(done, runs_end="2027-01-08T05:00:00", days=6)], now=at("2027-01-08T20:00:00"), state=s2)
        self.assertEqual((s3["items"], [c["kind"] for c in rep3["cleared_today"]]), ({}, ["vote_key_returns"]))
        self.assertIsNone(render.needs_you(rep3))

    def test_a_bad_line_is_named_and_keeps_the_item(self):
        good = self.vk.jsonl([self.REAL])
        cases = [(good + "{not json\n", "line 2: not JSON"),
                 (good + json.dumps(dict(self.REAL, vote="same")) + "\n", "line 2: unknown vote `'same'`"),
                 (good + json.dumps(dict(self.REAL, night="2027-01-06 10:00")) + "\n",
                  "line 2: unreadable night `'2027-01-06 10:00'`"),
                 (good + json.dumps(dict(self.REAL, night="2027-01-06T10:00:00+00:00")) + "\n", "line 2: unreadable night"),
                 (good + json.dumps(dict(self.REAL, night="2027-13-06T10:00:00Z")) + "\n", "line 2: unreadable night"),
                 (good + json.dumps({k: v for k, v in self.REAL.items() if k != "old_key"}) + "\n", "line 2: no old_key"),
                 (good + "[1]\n", "line 2: not a JSON object")]
        for text, why in cases:
            vr, errors = self.read(text)
            self.assertIsNone(vr, why)
            self.assertEqual(len(errors), 1, why)
            self.assertIn(f"vote-key returns: .windycivi/vote_key_returns.jsonl {why}", errors[0])
        vr, _ = self.read(good)
        s1, _ = audit([self.nj(vr)], now=at("2027-01-06T20:00:00"))
        s2, rep = audit([self.nj(None, runs_end="2027-01-07T05:00:00", days=5, errors=errors)],
                        now=at("2027-01-07T20:00:00"), state=s1)
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["vote_key_returns:org/nj-222-scraper"], []))
        self.assertIn(f"NJ 222: {errors[0]}", rep["unreadable"])

    def test_a_missing_last_newline_reads_the_same(self):
        text = self.vk.jsonl([self.REAL, self.ret(1)])
        self.assertEqual(self.read(text.rstrip("\n")), self.read(text))
        self.assertEqual(self.read(text)[0]["returns"], 2)
        # A key holding U+2028 stays one line (lines end at "\n" only)
        vr, errors = self.read(self.vk.jsonl([self.ret(1, new_key="S1_SBA\u2028x")]))
        self.assertEqual((vr["returns"], errors), (1, []))

    def test_no_file_is_nothing_and_a_file_gone_keeps_an_open_item(self):
        import fetch
        vr, errors = self.read(None)
        self.assertEqual((vr, errors, self.vk._returns_calls), (None, [], [fetch.MAX_FILE_BYTES]))
        _, rep = audit([self.nj(None)], now=at("2027-01-06T20:00:00"))
        self.assertEqual((rep["new_items"], rep["unreadable"]), ([], []))
        s1, _ = audit([self.nj(self.read(self.vk.jsonl([self.REAL]))[0])], now=at("2027-01-06T20:00:00"))
        s2, rep = audit([self.nj(None, runs_end="2027-01-07T05:00:00", days=5)], now=at("2027-01-07T20:00:00"), state=s1)
        self.assertEqual(list(s2["items"]), ["vote_key_returns:org/nj-222-scraper"])
        self.assertIn("NJ 222: vote-key returns: .windycivi/vote_key_returns.jsonl is gone from data/nj-222, though "
                      "it's never removed and an item is open: kept as it was", rep["unreadable"])

    def test_manifests_are_read_once_and_the_limits_hold(self):
        import fetch
        from unittest import mock
        r = self.REAL
        renames = self.vk.jsonl([self.vk.pair(1)])
        m = {self.M1: self.vk.jsonl([self.settle(r)])}
        # With the renames file: the manifests it read settle the return and aren't read again
        _, _, calls = self.vk.fetched(renames, m, returns=self.vk.jsonl([r]))
        self.assertEqual((self.vk._returns["settled"], calls),
                         (1, [fetch.RENAMES_FILE, f"repos/data/nj-222/contents/{fetch.RELABELS_DIR}",
                              f"{fetch.RELABELS_DIR}/{self.M1}"]))
        # A bad manifest line with a renames file: each manifest fetched once, the line named for both reads
        bad = {self.M1: self.vk.jsonl([dict(self.settle(r), action="x")])}
        vk, renames_errors, calls = self.vk.fetched(renames, bad, returns=self.vk.jsonl([r]))
        self.assertEqual((vk, self.vk._returns, calls),
                         (None, None, [fetch.RENAMES_FILE, f"repos/data/nj-222/contents/{fetch.RELABELS_DIR}",
                                       f"{fetch.RELABELS_DIR}/{self.M1}"]))
        returns_errors = [e for e in self.vk._last if e.startswith(fetch.RETURNS_READ)]
        self.assertEqual([len(renames_errors), len(returns_errors)], [1, 1])
        self.assertIn("unknown action `'x'`", returns_errors[0])
        # A manifest download that failed there isn't tried again for the returns
        vk, _, calls = self.vk.fetched(renames, m, returns=self.vk.jsonl([r]), fail=(self.M1,))
        returns_errors = [e for e in self.vk._last if e.startswith(fetch.RETURNS_READ)]
        self.assertEqual((vk, self.vk._returns, calls.count(f"{fetch.RELABELS_DIR}/{self.M1}")), (None, None, 1))
        self.assertIn("the manifests didn't read (HTTP 502: Bad Gateway)", returns_errors[0])
        # Without a renames file (a returns file only): the returns read lists and reads them itself
        vr, errors = self.read(self.vk.jsonl([r]), m)
        self.assertEqual((vr["settled"], errors), (1, []))
        vr, errors = self.read(self.vk.jsonl([r]), bad)
        self.assertIsNone(vr)
        self.assertIn("unknown action `'x'`", errors[0])
        # ... and names a misnamed manifest as the renames read does
        self.read(self.vk.jsonl([r]), dict(m, **{"relabel-nj.jsonl": ""}))
        self.assertEqual([e for e in self.vk._last if e.startswith(fetch.RELABELS_NOTE)],
                         ["vote-key relabels: .windycivi/relabels/`'relabel-nj.jsonl'` not read (a manifest is named "
                          "<YYYY-MM-DD>-vote-keys-<commit7>.jsonl), so it relabels nothing"])
        # Every returns read asks for at most MAX_FILE_BYTES, and a longer one is refused
        self.assertEqual(set(self.vk._returns_calls), {fetch.MAX_FILE_BYTES})
        with mock.patch.object(fetch, "MAX_FILE_BYTES", 100):
            vr, errors = self.read("\n" * 101)
            self.assertIsNone(vr)
            self.assertIn(".windycivi/vote_key_returns.jsonl is 101 bytes (over 100): not read", errors[0])
        with mock.patch.object(fetch, "MAX_FILE_BYTES", 100), mock.patch.object(fetch, "MAX_REPO_BYTES", 150):
            vr, errors = self.read("\n" * 60, {self.M1: "\n" * 60}, renames="\n" * 60)
            self.assertIsNone(vr)
            self.assertIn("the returns file, renames file and manifests are over 150 bytes: not read", errors[0])


class Ready2027(unittest.TestCase):
    """Before 2027 (build plan, "Before 2027: freeze and check"): the settings frozen with a hash, a pair listed
    before its repo exists, and a schedule longer than daily (CA 2025-26 monthly, #595/#596)."""

    def healthy(self, n, end="2026-12-10T05:00:00"):
        return [repo(f"H{k}", daily(1000 * (k + 1), 4, lambda _: fresh(), end=end)) for k in range(n)]

    # ------------------------------------------------------------------ the frozen settings

    def test_the_settings_are_the_frozen_2027_set(self):
        import judge as judge_mod
        import settings as settings_mod
        sha = settings_mod.frozen_sha(SETTINGS, judge_mod.LATE_CONSTANTS)
        # A change to any setting's default, the settings file's values or the judge's limits fails here until
        # frozen-settings.json and FROZEN_SHA256 are regenerated: that's a new test period.
        self.assertEqual(sha, settings_mod.FROZEN_SHA256)
        self.assertEqual(json.loads((HERE / settings_mod.FROZEN_FILE).read_text()),
                         json.loads(json.dumps(settings_mod.frozen_set(SETTINGS, judge_mod.LATE_CONSTANTS))))
        readme = (HERE / "README.md").read_text()
        self.assertIn(f"`{settings_mod.FROZEN_SHA256}`", readme)
        self.assertIn("a new test period", readme)
        frozen = json.loads((HERE / settings_mod.FROZEN_FILE).read_text())
        self.assertEqual((frozen["settings_file"]["groups"]["slow-territory"]["quiet_days"],
                          frozen["settings_file"]["states"]["mp"]["quiet_days"], frozen["defaults"]["run_interval_hours"]),
                         (45, 21, 0))  # the territories' 45 / 21 days; schedules read from the cron

    def test_a_changed_value_is_named_a_changed_why_is_not(self):
        from unittest import mock
        import judge as judge_mod
        import settings as settings_mod
        _, rep = audit(self.healthy(3))
        self.assertIsNone(rep["settings_not_frozen"])
        self.assertNotIn("frozen 2027", render.daily_log(rep))
        worded = copy.deepcopy(SETTINGS)
        worded["states"]["mp"]["why"] = "Reworded."
        self.assertEqual(settings_mod.frozen_sha(worded, judge_mod.LATE_CONSTANTS), settings_mod.FROZEN_SHA256)
        for change in (lambda d: d["states"]["mp"].update(quiet_days=22),
                       lambda d: d["defaults"].update(missed_run_needs_you_hours=60),
                       lambda d: d["states"].update(pa={"why": "longer", "not_updated_needs_you": 5})):
            doc = copy.deepcopy(SETTINGS)
            change(doc)
            _, rep = audit(self.healthy(3), settings_doc=doc)
            self.assertEqual(len(rep["settings_not_frozen"]), 64)
            self.assertIn(f"settings aren't the frozen 2027 set (sha256 {rep['settings_not_frozen'][:12]}, frozen "
                          f"{settings_mod.FROZEN_SHA256[:12]}): a new test period", render.daily_log(rep))
        with mock.patch.dict(judge_mod.LATE_CONSTANTS, RETRY_HOURS=72):
            self.assertNotEqual(settings_mod.frozen_sha(SETTINGS, judge_mod.LATE_CONSTANTS), settings_mod.FROZEN_SHA256)
        _, rep = audit(self.healthy(3), settings_doc=None)  # no file: the code defaults alone aren't the set
        self.assertIsNotNone(rep["settings_not_frozen"])

    def test_s7_session_listed_unknown_has_words(self):  # the failure type #711 adds
        import judge as judge_mod
        self.assertEqual(judge_mod.words("S7_SESSION_LISTED_UNKNOWN"), "the site lists a session the scraper doesn't know yet (a new session?)")

    def test_an_unquoted_date_is_a_problem_not_a_crash(self):
        import settings as settings_mod
        import yaml
        doc = yaml.safe_load("defaults: {}\nstates:\n  pa:\n    why: a start date\n    since: 2027-01-05\n")
        self.assertIsInstance(doc["states"]["pa"]["since"], dt.date)
        self.assertEqual(len(settings_mod.frozen_sha(doc, {})), 64)
        _, rep = audit(self.healthy(3), settings_doc=doc)
        self.assertTrue(any("since" in p for p in rep["settings_problems"]), rep["settings_problems"])
        self.assertIsNotNone(rep["settings_not_frozen"])

    def test_settings_ok_only_without_problems_and_frozen(self):
        import settings as settings_mod
        _, rep = audit(self.healthy(3))

        def health(problems, not_frozen):
            r = dict(rep, settings_problems=problems, settings_not_frozen=not_frozen)
            return next(line for line in render.daily_log(r).splitlines() if line.startswith("**Health:**"))
        frozen_words = f"frozen {settings_mod.FROZEN_SHA256[:12]}): a new test period"
        line = health([], None)  # no problems, frozen
        self.assertIn("settings OK", line)
        line = health(["state pa: unknown setting `x`"], None)  # problems, frozen: no "settings OK"
        self.assertIn("audit-settings.yml: state pa: unknown setting `x`", line)
        self.assertNotIn("settings OK", line)
        line = health([], "ab" * 32)  # no problems, not frozen
        self.assertIn(frozen_words, line)
        self.assertNotIn("settings OK", line)
        line = health(["state pa: unknown setting `x`"], "ab" * 32)  # both
        self.assertIn("audit-settings.yml: state pa", line)
        self.assertIn(frozen_words, line)
        self.assertNotIn("settings OK", line)

    # ------------------------------------------------------------------ listed, not created yet

    def fetched(self, scraper_exists, repo_fails=False, known=(), workflow_raises=None):
        import fetch
        from github_api import ApiError
        calls = []

        class Api:
            def get(self, path):
                calls.append(path)
                if workflow_raises is not None and path.endswith("/actions/workflows/openstates-scrape.yml"):
                    raise workflow_raises
                if path == "repos/org/ak-35-scraper":
                    if repo_fails:
                        raise ApiError(502, "Bad Gateway")
                    if scraper_exists:
                        return {"name": "ak-35-scraper"}
                raise ApiError(404, "Not Found")

            def get_pages(self, path, key, max_pages=5):
                calls.append(path)
                raise ApiError(404, "Not Found")

            def raw(self, repo, path, ref=None, max_bytes=None):
                calls.append(f"{repo}:{path}")
                raise ApiError(404, "Not Found")
        r = fetch.fetch_repo(Api(), {"name": "AK 35", "scraper": "org/ak-35-scraper", "data": "data/ak-35",
                                     "kind": "pair", "state": "ak", "session": "35", "schedule": "0 4 * * *",
                                     "runner": "github", "seeded": False}, NOW, "2026-12-01", set(known))
        return r, calls

    def test_a_pair_listed_before_its_repo_exists_is_one_fact(self):
        r, calls = self.fetched(scraper_exists=False)
        self.assertEqual((r["not_created"], r["errors"], calls),
                         (True, [], ["repos/org/ak-35-scraper/actions/workflows/openstates-scrape.yml",
                                     "repos/org/ak-35-scraper"]))
        # A repo that exists: its 404s are still errors, as before (the 4 lines the audit wrote for a missing repo)
        r, calls = self.fetched(scraper_exists=True)
        self.assertFalse(r["not_created"])
        self.assertEqual([e.split(":")[0] for e in r["errors"]], ["workflow", "workflow file", "run history",
                                                                   "format runs"])
        # The repo read itself failing: an error, never "not created"
        r, _ = self.fetched(scraper_exists=False, repo_fails=True)
        self.assertFalse(r["not_created"])
        self.assertEqual([e.split(":")[0] for e in r["errors"]][:2], ["scraper repo", "workflow"])

    def test_listed_not_created_is_one_line_never_a_failure(self):
        new = repo("AK 35", [], session="35", state="ak", not_created=True, cron_live=None, workflow_state=None)
        _, rep = audit([new] + self.healthy(3))
        log = render.daily_log(rep)
        self.assertEqual((rep["not_created"], rep["unreadable"], rep["new_items"], rep["repos_checked"],
                          rep["cron_not_checked"], rep["run_problems"]), (["AK 35"], [], [], 3, [], []))
        self.assertIn("**Listed, not created yet:** AK 35 (in jurisdictions.yml, no scraper repo on GitHub yet: "
                      "nothing to check, not a failure).", log)
        self.assertIn("all inputs read", log)
        self.assertNotIn("Couldn't read", log)
        self.assertIsNone(render.needs_you(rep))
        # Before: the same pair as the fetch wrote it until now, four 404 lines in "Couldn't read"
        old = repo("AK 35", [], session="35", state="ak", cron_live=None, workflow_state=None, errors=[
            f"{w}: HTTP 404: Not Found" for w in ("workflow", "workflow file", "run history", "format runs")])
        _, rep = audit([old] + self.healthy(3))
        self.assertEqual(len(rep["unreadable"]), 4)
        # An item open for it stays as it was; with runs judged before, the 404 is unreadable, not "not created"
        s1, _ = audit([repo("AK 35", daily(1, 3, lambda k: fresh(), end="2026-12-08T08:00:00"), session="35",
                            state="ak")] + self.healthy(3))
        self.assertEqual(list(s1["items"]), ["missed:org/ak-35-scraper"])
        s2, rep = audit([new] + self.healthy(3, end="2026-12-11T05:00:00"), now=at("2026-12-11T20:00:00"), state=s1)
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["missed:org/ak-35-scraper"], []))
        self.assertEqual((rep["not_created"], rep["runs_not_checked"]), ([], ["AK 35"]))

    def test_a_repo_that_disappears_is_unreadable_not_listed_not_created(self):
        # NJ 222 with good runs, then a 404: named under Couldn't read and Runs not checked, as on main
        nj = lambda runs, **kw: repo("NJ 222", runs, session="222", state="nj", **kw)  # noqa: E731
        s1, rep1 = audit([nj(daily(1, 4, lambda k: fresh()))] + self.healthy(3))
        self.assertEqual((rep1["new_items"], rep1["unreadable"]), ([], []))
        gone = nj([], not_created=True, cron_live=None, workflow_state=None)
        _, rep = audit([gone] + self.healthy(3, end="2026-12-11T05:00:00"), now=at("2026-12-11T20:00:00"), state=s1)
        log = render.daily_log(rep)
        self.assertEqual((rep["not_created"], rep["runs_not_checked"], rep["cron_not_checked"]),
                         ([], ["NJ 222"], ["NJ 222"]))
        self.assertIn("NJ 222: scraper repo: HTTP 404 (its runs were judged before: deleted, renamed or made private?)",
                      rep["unreadable"])
        self.assertNotIn("Listed, not created yet", log)
        self.assertNotIn("all inputs read", log)
        # The fetch: a repo with runs judged before never reads as not created; its 404s stay errors (main's lines)
        r, calls = self.fetched(scraper_exists=False, known={5})
        self.assertFalse(r["not_created"])
        self.assertNotIn("repos/org/ak-35-scraper", calls)
        self.assertEqual([e.split(":")[0] for e in r["errors"]][:3], ["workflow", "workflow file", "run history"])

    def test_a_garbled_workflow_reply_is_one_error_not_a_crash(self):
        for exc in (ValueError("Expecting value: line 1 column 1 (char 0)"), KeyError("state")):
            r, _ = self.fetched(scraper_exists=True, workflow_raises=exc)
            self.assertFalse(r["not_created"])
            self.assertEqual(r["errors"][0].split(":")[0], "workflow")

    # ------------------------------------------------------------------ schedules longer than daily

    def test_cron_next(self):
        import judge as judge_mod
        t = at("2026-12-15T03:27:59")
        cases = {"3 7 2 * *": "2027-01-02T07:03:00Z", "0 4 * * *": "2026-12-15T04:00:00Z",
                 "30 3 * * *": "2026-12-15T03:30:00Z", "20 3 * * *": "2026-12-16T03:20:00Z", "*/15 * * * *": "2026-12-15T03:30:00Z",
                 "0 12 * * 1": "2026-12-21T12:00:00Z", "0 12 * * 7": "2026-12-20T12:00:00Z",
                 "0 0 1,15 * *": "2027-01-01T00:00:00Z", "0 6 1 1 *": "2027-01-01T06:00:00Z",
                 "0 6 13 * 5": "2026-12-18T06:00:00Z",  # day of month or day of week, as cron
                 "0 4-6/2 * * *": "2026-12-15T04:00:00Z",
                 "0 6 */2 * 5": "2026-12-25T06:00:00Z"}  # "*/2" counts as unrestricted, so odd day AND Friday (not 12-15, not 12-18)
        for expr, want in cases.items():
            self.assertEqual(iso(judge_mod.cron_next(expr, t)), want, expr)
        for bad in ("manual", "", "0 4 * *", "61 4 * * *", "x 4 * * *", "*/0 * * * *", "0 4 31 2 *"):
            self.assertIsNone(judge_mod.cron_next(bad, t), bad)

    def ca(self, now):
        # CA 2025-26: its last scheduled run 12-15 (daily then); monthly since #595/#596, day 2 at 07:03
        ca = repo("CA 20252026", [run(1, "2026-12-15T03:27:59")], schedule="3 7 2 * *", session="20252026",
                  state="ca")
        end = iso(now - dt.timedelta(hours=15))[:-1]
        return audit([ca] + self.healthy(3, end=end), now=now)

    def test_a_monthly_pair_not_due_leaves_the_fleet_line(self):
        # Mid-January: CA ran at its 01-02 slot (next 02-02); four daily repos with no scheduled run for 80 h
        ca = repo("CA 20252026", [run(1, "2027-01-02T07:05:00")], schedule="3 7 2 * *", session="20252026", state="ca")
        daily4 = [repo(f"R{k}", daily(100 * (k + 1), 3, lambda _: fresh(), end="2027-01-12T04:00:00")) for k in range(4)]
        _, rep = audit([ca] + daily4, now=at("2027-01-15T12:00:00"))
        self.assertEqual(rep["new_items"], [])
        self.assertEqual(rep["fleet"], ["No scheduled scrape was created for any of the 4 scheduled repos in over 30 h "
                                        "(GitHub, not the scrapers). 1 more with a longer schedule weren't due a run yet."])
        # Once CA is due and late too, it counts in the five
        _, rep = audit([ca] + daily4, now=at("2027-02-04T12:00:00"))
        self.assertEqual(rep["new_items"], [])
        self.assertEqual(rep["fleet"], ["No scheduled scrape was created for any of the 5 scheduled repos in over 30 h "
                                        "(GitHub, not the scrapers)."])

    def test_a_monthly_pair_is_late_only_after_its_slot(self):
        # Tonight's audit (01-01 23:37 UTC): 428 h since its last run, but the next slot is 01-02 07:03
        _, rep = self.ca(at("2027-01-01T23:37:00"))
        self.assertEqual((rep["new_items"], [p for p in rep["run_problems"] if p.startswith("CA")]), ([], []))
        # 6 h after the slot with no run: the daily log says so, with when it was due
        _, rep = self.ca(at("2027-01-02T13:10:00"))
        self.assertIn("CA 20252026: no scheduled run for 442 h (its schedule `3 7 2 * *`: due 01-02 07:03 UTC)",
                      rep["run_problems"])
        self.assertEqual(rep["new_items"], [])
        # 30 h after it: needs you
        _, rep = self.ca(at("2027-01-03T13:10:00"))
        self.assertEqual([it["what"] for it in rep["new_items"]],
                         ["CA 20252026: no scheduled run for 466 h (its schedule `3 7 2 * *`: due 01-02 07:03 UTC)"])
        self.assertEqual(rep["new_items"][0]["since"], "2027-01-02T07:03:00Z")  # from the missed slot, not the last run

    def test_daily_pairs_are_as_before_and_an_interval_setting_only_for_an_unread_cron(self):
        import judge as judge_mod
        for cron in ("0 4 * * *", "0 4,16 * * *", "*/30 * * * *"):
            self.assertEqual(judge_mod.run_allowance(cron, at("2026-12-09T04:10:00"), {"run_interval_hours": 0}), 0.0)
        self.assertEqual(judge_mod.run_allowance("0 12 * * 1", at("2026-12-14T12:05:00"), {"run_interval_hours": 0}),
                         approx_equal(143.9166, 0.001))  # to the next Monday 12:00, less a day
        self.assertEqual(judge_mod.run_allowance("not a cron", at("2026-12-14T12:05:00"), {"run_interval_hours": 0}),
                         0.0)  # a cron that doesn't read: the daily limits, so it's never hidden
        self.assertEqual(judge_mod.run_allowance("not a cron", at("2026-12-14T12:05:00"), {"run_interval_hours": 168}),
                         144.0)  # the setting: only for a cron that can't be read
        self.assertEqual(judge_mod.run_allowance("0 4 * * *", at("2026-12-14T12:05:00"), {"run_interval_hours": 168}),
                         0.0)  # a cron that reads wins: a leftover setting can't hide a daily repo's missed runs
        doc = {"defaults": SETTINGS["defaults"], "states": {"bb": {"why": "a weekly run", "run_interval_hours": 168}}}
        odd = "0 4 31 2 *"  # names no real date: doesn't read
        late60 = repo("BB", daily(10, 3, lambda k: fresh(), end="2026-12-08T08:00:00"), schedule=odd)
        _, rep = audit([late60] + self.healthy(3), settings_doc=doc)
        self.assertEqual((rep["new_items"], rep["run_problems"]), ([], []))
        daily60 = repo("BB", daily(10, 3, lambda k: fresh(), end="2026-12-08T08:00:00"))
        _, rep = audit([daily60] + self.healthy(3), settings_doc=doc)
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["missed"])


def approx_equal(value, tol):
    class Approx:
        def __eq__(self, other):
            return abs(other - value) <= tol

        def __repr__(self):
            return f"≈{value}"
    return Approx()


def frun(i, created, conclusion="failure", status="completed"):
    return {"created_at": created, "status": status, "conclusion": conclusion if status == "completed" else None,
            "id": i, "html_url": f"https://example/format/{i}"}


def judge_mod_code(value, n):
    from fetch import _cap
    return _cap(value, n)


# #722's extract red, as actions/extract/scripts/no_bills.sh writes it
NO_BILLS_ERR = {"title": "No bills", "message": "Format has run (0123456) but this repo has no bills: check "
                ".windycivi/errors/ (a wrong session id files every bill under wrong_session/)."}
# #722's red, as check_new_data.sh writes it (its ::error title and message)
WAITING = {"title": "First load waiting", "message": "First load waiting more than 48 h for a complete scrape; the last "
           "complete-scrape marker is missing. Start a scrape by hand. (auto-save abc1234, waiting 49 h)"}


class FormatRed(unittest.TestCase):
    """Format red reaches Needs you (#722's review, S2): a never-formatted repo's red first format at once (#722's
    first load held over 48 h), a formatted repo's on the second red night in a row, on-demand pairs too."""

    def healthy(self, n, end="2026-12-10T05:00:00"):
        return [repo(f"H{k}", daily(1000 * (k + 1), 4, lambda _: fresh(), end=end),
                     format_runs=[frun(9000 + k, end[:10] + "T06:00:00Z", "success")]) for k in range(n)]

    def night(self, r, day, state=None):
        end = f"2026-12-{day:02d}T05:00:00"
        return audit([r] + self.healthy(3, end=end), now=at(f"2026-12-{day:02d}T20:00:00"), state=state)

    def test_a_new_repos_red_first_format_needs_you_at_once(self):
        nd = repo("ND 70", daily(1, 4, lambda _: fresh()), session="70", state="nd", new_bills_seen=None,
                  format_runs=[frun(7, "2026-12-10T06:00:00Z")], format_error={"run": 7, **WAITING})
        _, rep = self.night(nd, 10)
        self.assertEqual([(it["kind"], it["what"], it["evidence"]) for it in rep["new_items"]],
                         [("first_format_failed", "ND 70: the first format of data/nd-70 failed: its first load waited "
                           "more than 48 h for a complete scrape, so nothing is loaded", "https://example/format/7")])
        self.assertIn("start a scrape by hand", rep["new_items"][0]["check"])
        log = render.daily_log(rep)
        self.assertIn("format failed: ND 70", log)  # not "no new-bill record yet", as on a normal first night
        self.assertNotIn("no new-bill record yet", log)
        # Another red first format: its annotation, inert, in the item
        other = dict(nd, format_error={"run": 7, "title": "", "message": "Process completed with exit code 1."})
        _, rep = self.night(other, 10)
        self.assertEqual(rep["new_items"][0]["what"],
                         "ND 70: the first format of data/nd-70 failed (`'Process completed with exit code 1.'`)")
        # Held (green, #722's notice), or no format run yet: the first night's line, nothing for Needs you
        for fr in ([frun(7, "2026-12-10T06:00:00Z", "success")], []):
            _, rep = self.night(dict(nd, format_runs=fr, format_error=None), 10)
            self.assertEqual(rep["new_items"], [])
            self.assertIn("no new-bill record yet (format hasn't written one): ND 70", render.daily_log(rep))

    def test_an_on_demand_pair_with_a_red_format_run(self):
        # FL's manual pair, no scraper run since the last audit (idle): still judged when a format run exists
        fl = repo("FL 2025", [], schedule="manual", session="2025", state="fl", new_bills_seen=None, cron_live=[],
                  format_runs=[frun(8, "2026-12-10T06:00:00Z")], format_error={"run": 8, **WAITING})
        _, rep = self.night(fl, 10)
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["first_format_failed"])
        self.assertIn("format failed: FL 2025", render.daily_log(rep))
        # Idle with no format run: skipped, as before
        _, rep = self.night(dict(fl, format_runs=[], format_error=None), 10)
        self.assertEqual(rep["new_items"], [])
        self.assertNotIn("FL 2025", render.daily_log(rep).split("**New bills")[1].split("\n")[0])

    def test_a_formatted_repo_red_two_nights_needs_you_and_green_clears(self):
        runs = [frun(1, "2026-12-09T06:00:00Z", "success")]
        oh = lambda fr, day: repo("OH", daily(1, 4, lambda _: fresh(), end=f"2026-12-{day:02d}T05:00:00"),  # noqa: E731
                                  format_runs=fr)
        # Night 1 red: the daily log's line only
        s1, rep = self.night(oh(runs + [frun(2, "2026-12-10T06:00:00Z")], 10), 10)
        self.assertEqual(rep["new_items"], [])
        self.assertIn("format failed: OH", render.daily_log(rep))
        # Night 2 red: Needs you, with the newest red run, since the first
        fr2 = runs + [frun(2, "2026-12-10T06:00:00Z"), frun(3, "2026-12-11T06:00:00Z")]
        s2, rep = self.night(oh(fr2, 11), 11, s1)
        self.assertEqual([(it["kind"], it["what"], it["evidence"], it["since"]) for it in rep["new_items"]],
                         [("format_failed", "OH: format of data/oh failed 2 nights in a row", "https://example/format/3",
                           "2026-12-10T06:00:00Z")])
        # Night 3 still red: the same item, 3 nights
        fr3 = fr2 + [frun(4, "2026-12-12T06:00:00Z")]
        s3, rep = self.night(oh(fr3, 12), 12, s2)
        self.assertEqual((rep["new_items"], s3["items"]["format:org/oh-scraper"]["what"]),
                         ([], "OH: format of data/oh failed 3 nights in a row"))
        # A night without a format run keeps it; the next green clears it
        s4, rep = self.night(oh(fr3, 14), 14, s3)
        self.assertIn("format:org/oh-scraper", s4["items"])
        s5, rep = self.night(oh(fr3 + [frun(5, "2026-12-15T06:00:00Z", "success")], 15), 15, s4)
        self.assertEqual((s5["items"], [c["what"] for c in rep["cleared_today"]]),
                         ({}, ["OH: format of data/oh failed 3 nights in a row"]))

    # ------------------------------------------------------------------ one fleet item for a red night

    def fleet_night(self, day, red, state=None, green=0, fr_extra=None):
        """`red` formatted repos whose format failed on `day` (and the day before), `green` healthy ones."""
        end = f"2026-12-{day:02d}T05:00:00"
        reds = [repo(f"R{k}", daily(100 * (k + 1), 4, lambda _: fresh(), end=end),
                     format_runs=[frun(10 * k + 1, f"2026-12-{day - 1:02d}T06:00:00Z"),
                                  frun(10 * k + 2, f"2026-12-{day:02d}T06:{k:02d}:00Z")] + (fr_extra or []))
                for k in range(red)]
        greens = [repo(f"G{k}", daily(1000 * (k + 1), 4, lambda _: fresh(), end=end),
                       format_runs=[frun(500 + k, f"2026-12-{day:02d}T06:00:00Z", "success")]) for k in range(green)]
        return audit(reds + greens, now=at(f"2026-12-{day:02d}T20:00:00"), state=state)

    def test_red_on_many_repos_is_one_fleet_item(self):
        s1, rep = self.fleet_night(10, 4, green=1)
        self.assertEqual([(it["kind"], it["what"], it["evidence"], it["since"], it["count"]) for it in rep["new_items"]],
                         [("fleet_format", "Fleet: format failed on 4 repos on the same night (GitHub or format itself, "
                           "not the scrapers): R0, R1, R2 and 1 more", "https://example/format/32",
                           "2026-12-09T00:00:00Z", 4)])  # no R0…R3 items, though each is red 2 nights in a row
        self.assertEqual(list(s1["items"]), ["fleet:format:2026-12-09"])
        # Exactly 3 (fleet_min_states): named without "more"
        _, rep = self.fleet_night(10, 3)
        self.assertTrue(rep["new_items"][0]["what"].endswith("not the scrapers): R0, R1, R2"))
        # 2: each its own item, as before
        _, rep = self.fleet_night(10, 2, green=1)
        self.assertEqual(sorted(it["kind"] for it in rep["new_items"]), ["format_failed", "format_failed"])

    def test_an_item_open_before_the_fleet_night_stays_and_the_fleet_clears(self):
        s1, rep = self.fleet_night(10, 2, green=1)  # R0, R1: their own items
        self.assertEqual(sorted(s1["items"]), ["format:org/r0-scraper", "format:org/r1-scraper"])
        before = dict(s1["items"]["format:org/r0-scraper"])
        s2, rep = self.fleet_night(11, 4, state=s1, green=1)  # now 4 red: one fleet item; R0's and R1's stay as they were
        self.assertEqual(sorted(s2["items"]), ["fleet:format:2026-12-10", "format:org/r0-scraper", "format:org/r1-scraper"])
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["fleet_format"])
        self.assertEqual({k: before[k] for k in ("what", "since", "count")},
                         {k: s2["items"]["format:org/r0-scraper"][k] for k in ("what", "since", "count")})
        # Nothing formatted anywhere the next night (no run at all): the fleet item is kept
        s3, _ = audit([repo(f"R{k}", daily(100 * (k + 1), 4, lambda _: fresh(), end="2026-12-12T05:00:00"),
                            format_runs=[]) for k in range(4)], now=at("2026-12-12T20:00:00"), state=s2)
        self.assertIn("fleet:format:2026-12-10", s3["items"])
        # Every repo green again: all clear
        s4, rep = audit([repo(f"R{k}", daily(100 * (k + 1), 4, lambda _: fresh(), end="2026-12-13T05:00:00"),
                              format_runs=[frun(700 + k, "2026-12-13T06:00:00Z", "success")]) for k in range(4)],
                        now=at("2026-12-13T20:00:00"), state=s3)
        self.assertEqual(s4["items"], {})

    def test_first_load_waiting_is_never_in_the_fleet(self):
        def new(k, day=10):
            return repo(f"N{k} 2027", daily(300 * (k + 1), 4, lambda _: fresh()), session="2027", state=f"n{k}",
                        new_bills_seen=None, format_runs=[frun(60 + k, f"2026-12-{day:02d}T06:00:00Z")],
                        format_error={"run": 60 + k, **WAITING})
        # 3 new repos, each red with #722's "First load waiting": 3 own items with the hand-start advice, no fleet
        _, rep = audit([new(k) for k in range(3)] + self.healthy(1), now=at("2026-12-10T20:00:00"))
        self.assertEqual(sorted(it["kind"] for it in rep["new_items"]), ["first_format_failed"] * 3)
        self.assertTrue(all("start a scrape by hand" in it["check"] for it in rep["new_items"]))
        # 3 ordinary reds plus 2 first-load reds: one fleet item for the 3, and the 2 on their own
        end = "2026-12-10T05:00:00"
        reds = [repo(f"R{k}", daily(100 * (k + 1), 4, lambda _: fresh(), end=end),
                     format_runs=[frun(10 * k + 1, "2026-12-09T06:00:00Z"), frun(10 * k + 2, f"2026-12-10T06:0{k}:00Z")])
                for k in range(3)]
        _, rep = audit(reds + [new(k) for k in range(2)], now=at("2026-12-10T20:00:00"))
        got = sorted((it["kind"], it["what"].split(":")[0] if it["kind"] != "fleet_format" else it["what"])
                     for it in rep["new_items"])
        self.assertEqual(got, [("first_format_failed", "N0 2027"), ("first_format_failed", "N1 2027"),
                               ("fleet_format", "Fleet: format failed on 3 repos on the same night (GitHub or format "
                                                "itself, not the scrapers): R0, R1, R2")])

    def test_a_long_outage_is_one_item_with_one_key_and_start(self):
        # 4 repos red every night for 7 nights; as fetch, each audit reads the last 3 days of runs
        state, keys = None, []
        for day in range(8, 15):
            end = f"2026-12-{day:02d}T05:00:00"
            reds = [repo(f"R{k}", daily(100 * (k + 1), 4, lambda _: fresh(), end=end),
                         format_runs=[frun(1000 * d + k, f"2026-12-{d:02d}T06:0{k}:00Z") for d in range(day - 2, day + 1)
                                      if d >= 8])
                    for k in range(4)]
            state, rep = audit(reds, now=at(f"2026-12-{day:02d}T20:00:00"), state=state)
            keys.append([(k, it["since"]) for k, it in state["items"].items()])
            self.assertEqual(rep["cleared_today"], [], day)
            self.assertEqual(len(rep["new_items"]), 1 if day == 8 else 0, day)
        self.assertEqual(keys, [[("fleet:format:2026-12-08", "2026-12-08T00:00:00Z")]] * 7)

    # ------------------------------------------------------------------ #722's "No bills", from extract

    def extract(self, conclusion="failure", err=None, i=77):
        return {"extract_run": {"id": i, "created_at": "2026-12-10T07:00:00Z", "conclusion": conclusion,
                                "html_url": f"https://example/extract/{i}"},
                "extract_error": {"run": i, **err} if err else None}

    def test_no_bills_from_extract_needs_you_had_bills_or_never(self):
        runs = [frun(1, "2026-12-10T06:00:00Z", "success")]
        never = repo("NY 2027-2028", daily(1, 4, lambda _: fresh()), session="2027-2028", state="ny",
                     new_bills_seen=None, format_runs=runs, **self.extract(err=NO_BILLS_ERR))
        had = repo("OH", daily(1, 4, lambda _: fresh()), format_runs=runs, **self.extract(err=NO_BILLS_ERR))
        for r in (never, had):
            s, rep = self.night(r, 10)
            self.assertEqual([(it["kind"], it["what"], it["evidence"], it["since"]) for it in rep["new_items"]],
                             [("no_bills", f"{r['name']}: format has run but {r['data']} has no bills",
                               "https://example/extract/77", "2026-12-10T07:00:00Z")])
            self.assertIn("wrong_session/ means a wrong session id", rep["new_items"][0]["check"])
            # The next green extract run clears it
            s2, rep = self.night(dict(r, **self.extract("success", i=78)), 11, s)
            self.assertEqual([c["kind"] for c in rep["cleared_today"]], ["no_bills"])

    def test_no_bills_only_by_its_exact_title_on_a_red_extract_run(self):
        runs = [frun(1, "2026-12-10T06:00:00Z", "success")]
        base = repo("OH", daily(1, 4, lambda _: fresh()), format_runs=runs)
        for ex in (self.extract(err={"title": "No bills!", "message": "x"}),  # another title
                   self.extract(err={"title": "", "message": "Process completed with exit code 1."}),
                   self.extract("success"),  # green
                   dict(self.extract("success"), extract_error={"run": 77, **NO_BILLS_ERR}),  # green, a stray why
                   dict(self.extract(err=NO_BILLS_ERR), extract_error={"run": 76, **NO_BILLS_ERR}),  # another run's
                   {"extract_run": None, "extract_error": None}):  # no extract run
            _, rep = self.night(dict(base, **ex), 10)
            self.assertEqual(rep["new_items"], [], ex)
        # A read that failed keeps an open item as it was
        s, _ = self.night(dict(base, **self.extract(err=NO_BILLS_ERR)), 10)
        s2, rep = self.night(dict(base, errors=["extract runs: HTTP 502: Bad Gateway"]), 11, s)
        self.assertEqual((list(s2["items"]), rep["cleared_today"]), (["no_bills:org/oh-scraper"], []))

    def test_fetch_reads_the_newest_extract_run_and_why_only_when_red(self):
        import fetch
        calls = []

        def api(conclusion):
            class Api:
                def get(self, path):
                    calls.append(path)
                    if "extract-text.yml/runs" in path:
                        return {"workflow_runs": [{"id": 90, "created_at": "2026-12-10T07:00:00Z", "event": "push",
                                                   "conclusion": conclusion, "html_url": "https://example/extract/90"}]}
                    if path.endswith("/runs/90/jobs"):
                        return {"jobs": [{"id": 91, "conclusion": "failure"}]}
                    if path.endswith("/check-runs/91/annotations"):
                        return [{"annotation_level": "failure", "title": "", "message": "Process completed with exit code 1."},
                                {"annotation_level": "failure", **NO_BILLS_ERR}]
                    raise fetch.ApiError(404, "Not Found")

                def get_pages(self, path, key, max_pages=5):
                    return []

                def raw(self, repo, path, ref=None, max_bytes=None):
                    raise fetch.ApiError(404, "Not Found")
            return Api()
        r = fetch.fetch_repo(api("failure"), repo("OH", []), NOW, "2026-12-09T00:00:00Z", {1})
        self.assertEqual((r["extract_run"]["id"], r["extract_error"]), (90, {"run": 90, **NO_BILLS_ERR}))
        self.assertEqual([c for c in calls if "extract" in c or "/runs/90/" in c or "check-runs" in c],
                         ["repos/data/oh/actions/workflows/extract-text.yml/runs?status=completed&per_page=10",
                          "repos/data/oh/actions/runs/90/jobs", "repos/data/oh/check-runs/91/annotations"])
        calls.clear()
        r = fetch.fetch_repo(api("success"), repo("OH", []), NOW, "2026-12-09T00:00:00Z", {1})
        self.assertEqual((r["extract_run"]["conclusion"], r["extract_error"]), ("success", None))
        self.assertEqual(len([c for c in calls if "extract" in c or "jobs" in c or "check-runs" in c]), 1)

    def test_no_bills_kept_past_a_newer_skipped_or_cancelled_extract_run(self):
        import fetch

        def api(newer):
            class Api:
                def get(self, path):
                    if "extract-text.yml/runs" in path:
                        return {"workflow_runs": [
                            {"id": 92, "created_at": "2026-12-11T07:00:00Z", "conclusion": newer,
                             "html_url": "https://example/extract/92"},
                            {"id": 90, "created_at": "2026-12-10T07:00:00Z", "conclusion": "failure",
                             "html_url": "https://example/extract/90"}]}
                    if path.endswith("/runs/90/jobs"):
                        return {"jobs": [{"id": 91, "conclusion": "failure"}]}
                    if path.endswith("/check-runs/91/annotations"):
                        return [{"annotation_level": "failure", **NO_BILLS_ERR}]
                    raise fetch.ApiError(404, "Not Found")

                def get_pages(self, path, key, max_pages=5):
                    return []

                def raw(self, repo, path, ref=None, max_bytes=None):
                    raise fetch.ApiError(404, "Not Found")
            return Api()
        runs = [frun(1, "2026-12-10T06:00:00Z", "success")]
        base = repo("OH", daily(1, 4, lambda _: fresh()), format_runs=runs)
        s, rep = self.night(dict(base, **self.extract(err=NO_BILLS_ERR, i=90)), 10)
        self.assertEqual([it["kind"] for it in rep["new_items"]], ["no_bills"])
        for newer in ("skipped", "cancelled"):
            r = fetch.fetch_repo(api(newer), repo("OH", []), NOW, "2026-12-09T00:00:00Z", {1})
            self.assertEqual((r["extract_run"]["id"], r["extract_error"]), (90, {"run": 90, **NO_BILLS_ERR}), newer)
            ex = {k: r[k] for k in ("extract_run", "extract_error")}
            s2, rep2 = self.night(dict(base, **ex), 11, s)
            self.assertEqual((list(s2["items"]), rep2["cleared_today"], rep2["new_items"]),
                             (["no_bills:org/oh-scraper"], [], []), newer)
            self.assertEqual(s2["items"]["no_bills:org/oh-scraper"]["evidence"], "https://example/extract/90")

    def test_an_annotation_is_capped_and_inert(self):
        long = "`@someone` [x](https://example) " + "y" * 200
        nd = repo("ND 70", daily(1, 4, lambda _: fresh()), session="70", state="nd", new_bills_seen=None,
                  format_runs=[frun(7, "2026-12-10T06:00:00Z")], format_error={"run": 7, "title": "", "message": long})
        _, rep = self.night(nd, 10)
        shown = rep["new_items"][0]["what"].split("failed (", 1)[1][:-1]
        self.assertEqual(shown, judge_mod_code(long, 80))
        self.assertTrue(shown.startswith("`") and shown.endswith("…`") and shown.count("`") == 2)
        self.assertLessEqual(len(shown), 84)

    def test_fetch_reads_why_only_for_a_newest_run_that_failed(self):
        import fetch
        calls = []

        class Api:
            def __init__(self, runs):
                self.runs = runs

            def get(self, path):
                calls.append(path)
                if path.endswith("/jobs"):
                    return {"jobs": [{"id": 11, "conclusion": "success"}, {"id": 12, "conclusion": "failure"}]}
                if path.endswith("/annotations"):
                    return [{"annotation_level": "failure", "title": "", "message": "Process completed with exit code 1."},
                            {"annotation_level": "warning", "title": "x", "message": "a warning"},
                            {"annotation_level": "failure", **WAITING}]
                raise fetch.ApiError(404, "Not Found")

            def get_pages(self, path, key, max_pages=5):
                calls.append(path)
                if "format.yml" in path:
                    return self.runs
                raise fetch.ApiError(404, "Not Found")

            def raw(self, repo, path, ref=None, max_bytes=None):
                raise fetch.ApiError(404, "Not Found")
        red = [frun(5, "2026-12-09T06:00:00Z", "success"), frun(6, "2026-12-10T06:00:00Z")]
        r = fetch.fetch_repo(Api(red), repo("ND 70", [], session="70", state="nd"), NOW, "2026-12-09T00:00:00Z", {1})
        self.assertEqual(r["format_error"], {"run": 6, **WAITING})  # ours before GitHub's exit-code line
        self.assertEqual([c for c in calls if "/runs/6/" in c or "check-runs" in c],
                         ["repos/data/nd-70/actions/runs/6/jobs", "repos/data/nd-70/check-runs/12/annotations"])
        self.assertEqual(r["format_runs"][-1]["html_url"], "https://example/format/6")
        calls.clear()
        r = fetch.fetch_repo(Api(red[:1]), repo("ND 70", [], session="70", state="nd"), NOW,
                             "2026-12-09T00:00:00Z", {1})  # the newest run green: nothing more read
        self.assertIsNone(r["format_error"])
        self.assertEqual([c for c in calls if "jobs" in c or "check-runs" in c], [])


if __name__ == "__main__":
    unittest.main(verbosity=1)
