#!/usr/bin/env python3
"""Offline test for backfill_logs.py: replays a tiny raw scraper repo built here.

    cd actions/format && python3 test_backfill_logs.py
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
import uuid
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
NIGHTS = ["2026-01-05T10:00:00+00:00", "2026-01-06T10:00:00+00:00", "2026-01-07T10:00:00+00:00",
          "2026-01-08T10:00:00+00:00"]
UPPER = '~{"classification": "upper"}'


def bill(identifier, actions, session="2026"):
    return {"identifier": identifier, "legislative_session": session,
            "sources": [{"url": f"https://example.gov/{identifier}", "note": ""}],
            "actions": [{"description": d, "date": t, "classification": [], "organization_id": UPPER} for d, t in actions]}


def vote(identifier, yes, no, rc="RC 1", start="2026-01-04T15:00:00+00:00"):
    return {"identifier": rc, "motion_text": "Third reading", "motion_classification": [], "start_date": start,
            "result": "pass" if yes > no else "fail", "organization": UPPER, "legislative_session": "2026",
            "bill_identifier": identifier, "votes": [],
            "counts": [{"option": "yes", "value": yes}, {"option": "no", "value": no}], "sources": [], "extras": {}}


def when(stamp):
    """first_seen as an instant: git writes UTC as "Z" or "+00:00" depending on version."""
    return datetime.fromisoformat(stamp.replace("Z", "+00:00"))


def lines(path):
    return [json.loads(l) for l in Path(path).read_text().splitlines() if l.strip()]


class Replays(unittest.TestCase):
    """A data repo with these bill folders and an empty raw repo; no tests of its own."""

    def make(self, *folders):
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self.raw, self.repo, self.reports = root / "raw", root / "repo", root / "reports"
        self.bills = self.repo / "country:us" / "state:zz" / "sessions" / "2026" / "bills"
        for b in folders:
            (self.bills / b).mkdir(parents=True)
            (self.bills / b / "metadata.json").write_text("{}")
        self.raw.mkdir()
        self.git("init", "-q")

    def tearDown(self):
        self._tmp.cleanup()

    def git(self, *args, env_date=None):
        env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
                   GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com")
        if env_date:
            env.update(GIT_AUTHOR_DATE=env_date, GIT_COMMITTER_DATE=env_date)
        subprocess.run(["git", "-C", str(self.raw), *args], check=True, env=env)

    def commit_scrape(self, night, records, names=None):
        """One scrape. `names`: the files' names, in the records' order (default: random, as OpenStates')."""
        data = self.raw / "_data" / "zz"
        if data.exists():
            for f in data.iterdir():
                f.unlink()
        data.mkdir(parents=True, exist_ok=True)
        for n, r in enumerate(records):
            kind = "vote_event" if "motion_text" in r else "bill"
            name = names[n] if names else f"{kind}_{uuid.uuid4()}.json"
            (data / name).write_text(json.dumps(r))
        (data / "jurisdiction_x.json").write_text("{}")
        self.git("add", "-A")
        self.git("commit", "-qm", f"scrape {night}", env_date=night)

    def run_backfill(self, *extra):
        return subprocess.run([sys.executable, str(HERE / "backfill_logs.py"), str(self.repo), str(self.raw),
                               "--report-dir", str(self.reports), *extra], capture_output=True, text=True, cwd=HERE)


class BackfillTest(Replays):
    def setUp(self):
        self.make("SB1", "SB2")
        intro = ("Introduced", "2026-01-02")
        nights = [
            [bill("SB 1", [intro]), vote("SB 1", 20, 10)],
            # New action listed first (scrapers list in any order), a correction of
            # the vote, a late vote from before, and a bill with no folder.
            [bill("SB 1", [("Passed", "2026-01-04"), ("Referred", "2026-01-03"), intro]),
             vote("SB 1", 21, 9), vote("SB 2", 5, 30, rc="RC 0", start="2025-12-01T15:00:00+00:00"),
             bill("SB 9", [intro])],
        ]
        nights.append(nights[1])  # night 3: the same data, new filenames
        # Night 4: the scraper rewords an action it already published.
        nights.append([bill("SB 1", [("Passed", "2026-01-04"), ("Referred", "2026-01-03"), ("Introduced in Senate", "2026-01-02")]),
                       vote("SB 1", 21, 9), vote("SB 2", 5, 30, rc="RC 0", start="2025-12-01T15:00:00+00:00")])
        for night, records in zip(NIGHTS, nights):
            self.commit_scrape(night, records)
        # A commit that doesn't touch _data/ (template update): ignored.
        (self.raw / "README.md").write_text("x")
        self.git("add", "-A")
        self.git("commit", "-qm", "template", env_date=NIGHTS[-1])

    def test_replay(self):
        done = self.run_backfill()
        self.assertEqual(done.returncode, 0, done.stderr)
        acts = lines(self.bills / "SB1" / "action_logs.jsonl")
        self.assertEqual([(a["action"]["description"], when(a["first_seen"])) for a in acts],
                         [("Introduced", when(NIGHTS[0])), ("Referred", when(NIGHTS[1])), ("Passed", when(NIGHTS[1])),
                          ("Introduced in Senate", when(NIGHTS[3]))])
        self.assertEqual(acts[3]["id"], acts[0]["id"])  # a rewording, not a new action
        votes = lines(self.bills / "SB1" / "vote_event_logs.jsonl")
        self.assertEqual([(v["vote_event"]["counts"][0]["value"], when(v["first_seen"])) for v in votes],
                         [(20, when(NIGHTS[0])), (21, when(NIGHTS[1]))])
        self.assertEqual(votes[0]["id"], votes[1]["id"])  # a correction keeps the id
        [late] = lines(self.bills / "SB2" / "vote_event_logs.jsonl")
        self.assertEqual(when(late["first_seen"]), when(NIGHTS[1]))
        self.assertFalse((self.bills / "SB9").exists())  # never created

        report = json.loads((self.reports / "log_backfill-zz.json").read_text())
        self.assertEqual(report["scrapes_replayed"], 4)
        self.assertEqual(report["action_corrections"], 1)
        self.assertEqual(report["action_rewordings_unpaired"], 0)
        self.assertEqual(report["vote_corrections"], 1)
        self.assertEqual(report["bills_missing_list"], [{"bill": "2026/SB9", "raw_files": 1}])

        # Re-run: resumes after the last scrape, changes nothing.
        before = {p: p.read_bytes() for p in self.bills.rglob("*.jsonl")}
        again = self.run_backfill()
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual({p: p.read_bytes() for p in self.bills.rglob("*.jsonl")}, before)

    def test_votes_are_checked_one_scrape_at_a_time(self):
        # A scrape holding two versions of one vote (OH HB 14) logs one; the same
        # pair again logs nothing; a new version and then a revert are both logged,
        # so the last line always matches the latest scrape.
        later = ["2026-01-09T10:00:00+00:00", "2026-01-10T10:00:00+00:00", "2026-01-11T10:00:00+00:00",
                 "2026-01-12T10:00:00+00:00"]
        pair = [vote("SB 2", 20, 10, rc="RC 7"), vote("SB 2", 10, 20, rc="RC 7")]
        for night, records in zip(later, [pair, pair, [vote("SB 2", 15, 15, rc="RC 7")], [pair[0]]]):
            self.commit_scrape(night, records)
        done = self.run_backfill()
        self.assertEqual(done.returncode, 0, done.stderr)
        rc7 = [v for v in lines(self.bills / "SB2" / "vote_event_logs.jsonl") if v["vote_event"]["identifier"] == "RC 7"]
        self.assertEqual([when(v["first_seen"]) for v in rc7], [when(n) for n in (later[0], later[2], later[3])])
        self.assertEqual([v["vote_event"]["counts"][0]["value"] for v in rc7[1:]], [15, 20])
        self.assertEqual(len({v["id"] for v in rc7}), 1)

    def test_refuses_repo_with_logs_and_no_cursor(self):
        (self.bills / "SB1" / "action_logs.jsonl").write_text("")
        done = self.run_backfill()
        self.assertEqual(done.returncode, 2)
        self.assertIn("already has .jsonl logs", done.stderr)

    def test_dry_run_writes_nothing(self):
        done = self.run_backfill("--dry-run")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(list(self.bills.rglob("*.jsonl")), [])
        self.assertFalse(self.reports.exists())



class BackfillFlipBackTest(Replays):
    """The backfill uses the nightly writer's rule: a wording the source goes back to is logged once as a
    correction (A -> B -> A -> A gives three lines, one id), as the nightly writer does (test_bill_nightly)."""

    def setUp(self):
        self.make("SB1")
        a, b = ("Passed Senate.", "2026-01-04"), ("Passed Senate. (CR S6841)", "2026-01-04")
        for night, wording in zip(NIGHTS, (a, b, a, a)):
            self.commit_scrape(night, [bill("SB 1", [wording])])

    def test_replay(self):
        done = self.run_backfill()
        self.assertEqual(done.returncode, 0, done.stderr)
        acts = lines(self.bills / "SB1" / "action_logs.jsonl")
        self.assertEqual([(a["action"]["description"], when(a["first_seen"])) for a in acts],
                         [("Passed Senate.", when(NIGHTS[0])), ("Passed Senate. (CR S6841)", when(NIGHTS[1])),
                          ("Passed Senate.", when(NIGHTS[2]))])
        self.assertEqual(len({a["id"] for a in acts}), 1)
        report = json.loads((self.reports / "log_backfill-zz.json").read_text())
        self.assertEqual(report["action_corrections"], 2)


class BackfillTwoCopiesTest(Replays):
    """Sartaj's review of #662, 1: two copies of one bill in each scrape that word an action differently. A scrape
    is every file of the bill in it, as in the nightly writer: the new wording is one correction, then nothing."""

    def setUp(self):
        self.make("SB1")
        self.old, self.new = ("Passed Senate.", "2026-01-04"), ("Passed Senate. (CR S6841)", "2026-01-04")

    def replay(self, copies):
        self.commit_scrape(NIGHTS[0], [bill("SB 1", [self.old])])
        for n, night in enumerate(NIGHTS[1:]):  # three nights with both copies, read in this order
            self.commit_scrape(night, copies, [f"bill_{n}a.json", f"bill_{n}b.json"])
        done = self.run_backfill()
        self.assertEqual(done.returncode, 0, done.stderr)
        acts = lines(self.bills / "SB1" / "action_logs.jsonl")
        self.assertEqual([(a["action"]["description"], when(a["first_seen"])) for a in acts],
                         [(self.old[0], when(NIGHTS[0])), (self.new[0], when(NIGHTS[1]))])
        self.assertEqual(len({a["id"] for a in acts}), 1)

    def test_the_new_copy_read_first(self):
        self.replay([bill("SB 1", [self.new]), bill("SB 1", [self.old])])

    def test_the_copy_left_alone_next_night_is_replayed(self):
        # review of 380037c43, 3: after a night with copies X [new] then Y [old], the log stays on the new wording
        # and Y was the bill's last file. A later scrape holding only Y (the same blob) was skipped as replayed, so
        # the backfill stayed on the new wording where the nightly writer appends the old one again.
        self.commit_scrape(NIGHTS[0], [bill("SB 1", [self.old])])
        self.commit_scrape(NIGHTS[1], [bill("SB 1", [self.new])])
        self.commit_scrape(NIGHTS[2], [bill("SB 1", [self.new]), bill("SB 1", [self.old])], ["bill_2a.json", "bill_2b.json"])
        self.commit_scrape(NIGHTS[3], [bill("SB 1", [self.old])], ["bill_3b.json"])
        done = self.run_backfill()
        self.assertEqual(done.returncode, 0, done.stderr)
        acts = lines(self.bills / "SB1" / "action_logs.jsonl")
        self.assertEqual([(a["action"]["description"], when(a["first_seen"])) for a in acts],
                         [(self.old[0], when(NIGHTS[0])), (self.new[0], when(NIGHTS[1])), (self.old[0], when(NIGHTS[3]))])
        self.assertEqual(len({a["id"] for a in acts}), 1)

    def test_the_old_copy_read_first(self):
        self.replay([bill("SB 1", [self.old]), bill("SB 1", [self.new])])

if __name__ == "__main__":
    unittest.main()
