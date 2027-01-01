"""Tests for relabel_vote_keys.py: the one-time relabel of renamed vote keys."""
import contextlib
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from datetime import datetime, timedelta, timezone
from pathlib import Path

import relabel_vote_keys as R
from utils import bill_guards as G
from utils import log_jsonl as L

NJ = "S1379_upper_Reported_favorably_out_of_committee_SLA"
NJ_D = NJ + "_2026-02-17"  # the vote's own start day
PR = "https://public.senado.evotepr.com/api/reports/measures#29083"
X = [{"option": "yes", "voter_name": "Anderson", "voter_id": "a", "note": ""}]
Y = [{"option": "yes", "voter_name": "Cole", "voter_id": "c", "note": ""}]
FIX = [{"option": "yes", "value": 21}, {"option": "no", "value": 10}]
S1379 = "country:us/state:nj/sessions/222/bills/S1379"


def day(n):
    """Noon UTC on day n of 2027: one manifest per repo per UTC day, so a test that applies twice moves a day on."""
    return datetime(2027, 1, 1 + n, 12, tzinfo=timezone.utc)


def vote(key, rows=X, counts=None, start="2026-02-17T18:10:05+00:00", motion="Reported favorably", classification=None):
    return {"dedupe_key": key, "identifier": "", "motion_text": motion, "motion_classification": classification or [],
            "start_date": start, "result": "pass", "organization": '~{"classification": "upper"}',
            "legislative_session": "222", "bill_identifier": "S1379", "votes": rows,
            "counts": counts or [{"option": "yes", "value": 20}, {"option": "no", "value": 11}],
            "sources": [{"url": "https://www.njleg.state.nj.us/x", "note": ""}], "extras": {}}


def git(repo, *args):
    return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True, text=True).stdout.strip()


class Repo(unittest.TestCase):
    """A data repo checkout on main, pushed to a bare origin, with one bill (S1379) or more."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        root = Path(self._tmp.name)
        self.origin, self.repo, self.scrape = root / "origin.git", root / "repo", root / "scrape"
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(self.origin)], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", str(self.repo)], check=True)
        git(self.repo, "config", "user.name", "test")
        git(self.repo, "config", "user.email", "test@example.invalid")
        git(self.repo, "remote", "add", "origin", str(self.origin))
        self.scrape.mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def bill(self, name="S1379"):
        path = self.repo / "country:us" / "state:nj" / "sessions" / "222" / "bills" / name
        path.mkdir(parents=True, exist_ok=True)
        return path

    def nights(self, *nights, name="S1379", findings=True):
        """Each night's scrape for the bill, through the nightly writer: with findings on, as this branch's
        nightly runs (BillGuards keeps the likely renames in the renames file); off, as main's did."""
        for i, votes in enumerate(nights):
            seen = f"2026-12-{10 + i:02d}T10:00:00+00:00"
            found = [] if findings else None
            L.append_votes(self.bill(name), [L.vote_event_line(v, seen) for v in votes], "nj", findings=found)
            if findings:
                guards = G.BillGuards(self.repo / ".windycivi" / "errors", "nj", seen)
                guards.vote_keys = found
                with contextlib.redirect_stdout(io.StringIO()):
                    guards.finish()

    def renames(self):
        return R.renames_file(self.repo)

    def publish(self):
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "nightly")
        git(self.repo, "push", "-q", "origin", "main")

    def scraped(self, *keys):
        for n, key in enumerate(keys):
            (self.scrape / f"vote_event_{n}.json").write_text(json.dumps({"dedupe_key": key}), encoding="utf-8")

    def log(self, name="S1379"):
        return L.read_lines(self.bill(name) / L.VOTE_EVENT_LOG_FILE)

    def votes(self, name="S1379"):
        return L.read_votes(self.bill(name) / L.VOTE_EVENT_LOG_FILE)

    def reasons(self, report):
        return [p["reason"] for p in report["declined"]]


class Relabel(Repo):
    def test_every_apply_refuses_without_the_gate_flag_even_with_nothing_declined(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        dry = R.run(self.repo, self.scrape)
        self.assertEqual((len(dry["accepted"]), dry["declined"]), (1, []))  # 0 declined: the gate still holds
        before = (self.bill() / L.VOTE_EVENT_LOG_FILE).read_bytes()
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True)
        for pr in ("#689", "#690", "follow-up to #684", "returns reader", "--auditor-ready", "nothing written"):
            self.assertIn(pr, str(e.exception))
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-list", "--count", "origin/main..HEAD")), ("", "0"))
        self.assertEqual((self.bill() / L.VOTE_EVENT_LOG_FILE).read_bytes(), before)
        self.assertFalse((self.repo / R.MANIFEST_DIR).exists())
        # The CLI too, and its help names the four.
        cli = subprocess.run([sys.executable, str(Path(R.__file__)), str(self.repo), "--scrape", str(self.scrape), "--apply"],
                             capture_output=True, text=True)
        self.assertNotEqual(cli.returncode, 0)
        self.assertIn("#690", cli.stderr)
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")
        helped = subprocess.run([sys.executable, str(Path(R.__file__)), "--help"], capture_output=True, text=True).stdout
        self.assertIn("returns reader", " ".join(helped.split()))

    def test_a_dated_rename_becomes_one_vote_under_its_old_id_and_key_the_scraper_sends(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        first_id = self.log()[0]["id"]
        self.assertEqual(len(self.votes()), 2)  # as main writes it
        dry = R.run(self.repo, self.scrape)
        self.assertEqual([(p["rule"], p["vote"], p["old_key"], p["new_key"]) for p in dry["accepted"]],
                         [("added_day", "identical", NJ, NJ_D)])
        self.assertEqual((dry["votes_before"], dry["votes_after"]), (2, 1))
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")  # the dry run wrote nothing
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual([(l["id"], l["vote_event"]["dedupe_key"]) for l in self.log()], [(first_id, NJ_D), (first_id, NJ_D)])
        self.assertEqual(len(self.votes()), 1)
        # One commit, not pushed, with the manifest; the old key is kept there.
        self.assertEqual(git(self.repo, "rev-list", "--count", "origin/main..HEAD"), "1")
        [entry] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((entry["old_key"], entry["new_key"], entry["id"], entry["relabelled_lines"], entry["reided_lines"][0]["line"]),
                         (NJ, NJ_D, first_id, [1], 2))
        self.assertEqual(entry["commit_before"], git(self.repo, "rev-parse", "HEAD~1"))
        # A second run finds nothing.
        self.assertEqual(R.run(self.repo, self.scrape)["accepted"], [])
        # The next night, the writer matches the scraper's key by its own rule: nothing new, and a correction
        # goes under the old id.
        self.assertEqual(L.append_votes(self.bill(), [L.vote_event_line(vote(NJ_D), "2026-12-20T10:00:00+00:00")]), 0)
        self.assertEqual(L.append_votes(self.bill(), [L.vote_event_line(vote(NJ_D, counts=FIX), "2026-12-21T10:00:00+00:00")]), 1)
        self.assertEqual(self.log()[-1]["id"], first_id)
        self.assertEqual(len(self.votes()), 1)

    def test_a_corrected_dated_rename_is_one_vote_with_the_correction_current(self):
        # S1270 on nj-222: renamed and corrected in one scrape.
        self.nights([vote(NJ)], [vote(NJ_D, counts=FIX)])
        self.publish()
        self.scraped(NJ_D)
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual([(p["rule"], p["vote"]) for p in done["accepted"]], [("added_day", "differs")])
        [shown] = self.votes()
        self.assertEqual(shown["counts"], FIX)

    def test_an_added_part_rename_is_relabelled(self):
        self.nights([vote(PR)], [vote(PR + "-0003")])
        self.publish()
        self.scraped(PR + "-0003")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual([(p["rule"], p["vote"]) for p in done["accepted"]], [("added_part", "identical")])
        self.assertEqual(len(self.votes()), 1)

    def test_other_lines_and_bills_keep_their_bytes(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.nights([vote("A1_upper_3RDG")], name="A1")
        self.nights([vote("S2_upper_3RDG"), vote("S2_upper_CONCUR", motion="Concur")], name="S2")
        self.publish()
        self.scraped(NJ_D, "A1_upper_3RDG", "S2_upper_3RDG", "S2_upper_CONCUR")
        before = {p: p.read_bytes() for p in R.bill_logs(self.repo)}
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        changed = git(self.repo, "diff", "--name-only", "HEAD~1", "HEAD").splitlines()
        self.assertEqual(sorted(changed), sorted([done["manifest"], str((self.bill() / L.VOTE_EVENT_LOG_FILE).relative_to(self.repo))]))
        for path, raw in before.items():
            if path.parent.name != "S1379":
                self.assertEqual(path.read_bytes(), raw)
        old, new = before[self.bill() / L.VOTE_EVENT_LOG_FILE].split(b"\n"), (self.bill() / L.VOTE_EVENT_LOG_FILE).read_bytes().split(b"\n")
        for a, b in zip(old, new):  # each changed line differs only in dedupe_key or id
            if a != b:
                x, y = json.loads(a), json.loads(b)
                x["vote_event"].pop("dedupe_key"), y["vote_event"].pop("dedupe_key"), x.pop("id"), y.pop("id")
                self.assertEqual(x, y)

    def test_the_numbered_twin_identical_to_the_old_vote_is_the_rename_and_the_other_stays_a_vote(self):
        # A6319's shape: the old vote comes back under one key, a new roll call under the other.
        self.nights([vote(NJ, rows=X)], [vote(NJ_D, rows=Y), vote(NJ_D + "_2", rows=X)])
        self.publish()
        self.scraped(NJ_D, NJ_D + "_2")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual([(p["old_key"], p["new_key"]) for p in done["accepted"]], [(NJ, NJ_D + "_2")])
        self.assertEqual(sorted(v["votes"][0]["voter_name"] for v in self.votes()), ["Anderson", "Cole"])


class Declines(Repo):
    def test_an_old_key_still_in_the_current_scrape_is_two_roll_calls(self):
        # The log holds only what changed: a roll call still scraped unchanged never shows up again in it.
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.scraped(NJ, NJ_D)
        report = R.run(self.repo, self.scrape)
        self.assertEqual(self.reasons(report), ["the old key is still in the current scrape"])
        self.assertEqual(report["votes_after"], 2)

    def test_a_new_key_not_in_the_current_scrape_is_declined(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.scraped("S1379_upper_something_else")
        self.assertEqual(self.reasons(R.run(self.repo, self.scrape)), ["the new key isn't in the current scrape"])

    def test_an_old_key_that_came_back_is_declined(self):
        self.nights([vote(NJ, rows=X)], [vote(NJ_D, rows=X)], [vote(NJ, rows=Y)])
        self.scraped(NJ_D)
        self.assertEqual(self.reasons(R.run(self.repo, self.scrape)), ["the old key came back after the rename (two roll calls)"])

    def test_a_chain_is_declined(self):
        self.nights([vote(NJ)], [vote(NJ_D)], [vote(NJ_D + "-v2")])
        self.scraped(NJ_D + "-v2")
        report = R.run(self.repo, self.scrape)
        self.assertEqual(report["accepted"], [])
        self.assertEqual(set(self.reasons(report)), {"chain: the key was renamed again"})

    def test_twins_are_declined(self):
        lines = [{"id": "a", "vote_event": vote(NJ), "first_seen": "1"}, {"id": "b", "vote_event": vote(NJ_D), "first_seen": "2"},
                 {"id": "c", "vote_event": vote(NJ + "-x"), "first_seen": "2"}]
        pairs = [{"old_key": NJ, "new_key": NJ_D, "rule": "added_day", "vote": "identical", "night": "2", "extra": False},
                 {"old_key": NJ, "new_key": NJ + "-x", "rule": "added_part", "vote": "identical", "night": "2", "extra": False}]
        accepted, declined = R.check(Path("x"), lines, pairs, None)
        self.assertEqual((accepted, [d["reason"] for d in declined]), ([], ["twins: another pair has the same old or new key"] * 2))

    def test_an_old_id_that_holds_another_key_is_declined(self):
        lines = [{"id": "a", "vote_event": vote(NJ), "first_seen": "1"}, {"id": "a", "vote_event": vote("S1379_upper_OTHER"), "first_seen": "1"},
                 {"id": "b", "vote_event": vote(NJ_D), "first_seen": "2"}]
        pairs = [{"old_key": NJ, "new_key": NJ_D, "rule": "added_day", "vote": "identical", "night": "2", "extra": False}]
        self.assertEqual([d["reason"] for d in R.check(Path("x"), lines, pairs, None)[1]], ["the old id also holds a third key"])

    def test_a_new_key_whose_hash_id_another_vote_shares_moves_alone(self):
        # #685: a new vote can get a taken "~hash" id. Lines are picked by key, so the other vote keeps its id.
        other = "S1379_upper_MOTION_TAB"
        lines = [{"id": "a", "vote_event": vote(NJ), "first_seen": "1"},
                 {"id": "a~1", "vote_event": vote(NJ_D), "first_seen": "2"},
                 {"id": "a~1", "vote_event": vote(other, rows=Y), "first_seen": "2"}]
        pairs = [{"old_key": NJ, "new_key": NJ_D, "rule": "added_day", "vote": "identical", "night": "2", "extra": False}]
        accepted, declined = R.check(Path("x"), lines, pairs, None)
        self.assertEqual(declined, [])
        after, _ = R.relabelled(lines, accepted)
        self.assertEqual([(l["id"], l["vote_event"]["dedupe_key"]) for l in after], [("a", NJ_D), ("a", NJ_D), ("a~1", other)])
        self.assertEqual(len(L.read_votes_of(after)), 2)

    def test_an_ambiguous_pair_is_left_for_a_person(self):
        # A4071 upper: the old key became two identical new keys. Both are noted, neither is applied.
        self.nights([vote(NJ)], [vote(NJ_D), vote(NJ_D + "_2")])
        self.publish()
        self.scraped(NJ_D, NJ_D + "_2")
        self.assertEqual(sorted(e["new_key"] for e in self.renames()), [NJ_D, NJ_D + "_2"])
        report = R.run(self.repo, self.scrape)
        self.assertEqual(report["accepted"], [])
        self.assertEqual(self.reasons(report), ["two or more new keys could be the old vote; a person decides"] * 2)
        self.assertEqual(report["votes_after"], report["votes_before"])

    def test_the_new_line_is_found_by_key_and_night_not_new_id(self):
        # new_id is only a hint (it can be an old id): the pair's night must be the new key's first line's, as times.
        lines = [{"id": "a", "vote_event": vote(NJ), "first_seen": "2026-12-10T10:00:00+00:00"},
                 {"id": "a", "vote_event": vote(NJ_D), "first_seen": "2026-12-11T10:00:00Z"}]
        pair = {"old_key": NJ, "new_key": NJ_D, "rule": "added_day", "vote": "identical", "extra": False, "new_id": "a"}
        self.assertEqual(R.check(Path("x"), lines, [{**pair, "night": "2026-12-11T10:00:00+00:00"}], None)[1], [])
        self.assertEqual([d["code"] for d in R.check(Path("x"), lines, [{**pair, "night": "2026-12-12T10:00:00Z"}], None)[1]],
                         ["n_has_earlier_lines"])
        self.assertEqual([d["code"] for d in R.check(Path("x"), lines, [{**pair, "night": "2026-12-11T09:00:00Z"}], None)[1]],
                         ["new_key_night_differs"])

    def test_neighbouring_roll_calls_are_never_pairs(self):
        ri = "https://status.rilegislature.gov/votereport.asp?id="
        self.nights([vote(ri + "22710")], [vote(ri + "22716")])
        self.nights([vote(ri + "2271")], [vote(ri + "22710")], name="S2")
        self.scraped(ri + "22716", ri + "22710")
        report = R.run(self.repo, self.scrape, extra=True)
        self.assertEqual((report["accepted"], report["declined"]), ([], []))


class Manifest(Repo):
    # The state auditor reads only names of this pattern, and only path/old_key/new_key from each line.
    AUDITOR = re.compile(r"^\d{4}-\d{2}-\d{2}-vote-keys-[0-9a-f]{7,40}\.jsonl$")

    def test_the_manifest_name_is_the_auditors_pattern_with_the_utc_date(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        head = git(self.repo, "rev-parse", "HEAD")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        name = Path(done["manifest"]).name
        self.assertRegex(name, self.AUDITOR)
        self.assertEqual(name, f"{datetime.now(timezone.utc).date().isoformat()}-vote-keys-{head[:7]}.jsonl")
        # 21:00 in Chicago on 01-01 is 01-02 in UTC.
        chicago = datetime(2027, 1, 1, 21, 0, tzinfo=timezone(timedelta(hours=-6)))
        self.assertEqual(R.manifest_name("0123456789abcdef", chicago), "2027-01-02-vote-keys-0123456.jsonl")
        # Its triples are no longer pending. Only a manifest of the auditor's pattern settles a pair.
        self.assertEqual(R.pending(self.repo), {})
        other = {"path": S1379, "old_key": "K", "new_key": "N", "rule": "added_day", "vote": "identical", "night": "2026-12-11T10:00:00Z"}
        with open(self.repo / R.RENAMES, "a", encoding="utf-8") as f:
            f.write(json.dumps(other) + "\n")
        (self.repo / R.MANIFEST_DIR / "notes.jsonl").write_text(json.dumps({**other, "action": "relabelled"}) + "\n")
        self.assertEqual([p["new_key"] for ps in R.pending(self.repo).values() for p in ps], ["N"])
        (self.repo / R.MANIFEST_DIR / "2027-01-01-vote-keys-abcdef0.jsonl").write_text(json.dumps({**other, "action": "relabelled"}) + "\n")
        self.assertEqual(R.pending(self.repo), {})


class Lines(Repo):
    """What the state auditor (#687) reads: every renames-file line and every manifest line."""
    RULE = re.compile(r"^[a-z_]{1,40}$")
    Z = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def assert_renames_lines(self, nights):
        lines = self.renames()
        self.assertTrue(lines)
        for e in lines:
            for field in ("path", "old_key", "new_key", "rule", "vote", "night"):
                self.assertIsInstance(e.get(field), str, (field, e))
                self.assertTrue(e[field], (field, e))
            self.assertRegex(e["rule"], self.RULE)
            self.assertIn(e["vote"], ("identical", "differs", "ambiguous"))
            self.assertRegex(e["night"], self.Z)
            self.assertIn(e["night"], nights)  # the rename night, never the run's time

    def assert_manifest_lines(self, manifest):
        lines = L.read_lines(self.repo / manifest)
        for line in lines:
            for field in ("path", "old_key", "new_key", "action"):
                self.assertIsInstance(line.get(field), str, (field, line))
                self.assertTrue(line[field], (field, line))
            self.assertIn(line["action"], ("relabelled", "declined"))
        return lines

    def test_a_relabelled_and_a_declined_pair_each_get_a_manifest_line(self):
        self.nights([vote(NJ)], [vote(NJ_D)])  # a rename
        self.nights([vote(NJ, rows=X)], [vote(NJ_D, rows=X), vote(NJ_D + "_2", rows=X)], name="A4071")  # ambiguous
        self.publish()
        self.scraped(NJ_D, NJ_D + "_2")
        self.assert_renames_lines({"2026-12-11T10:00:00Z"})
        dry = R.run(self.repo, self.scrape)
        self.assertEqual(sorted(l["action"] for l in dry["manifest_lines"]), ["declined", "declined", "relabelled"])
        self.assertIn("manifest: 1 relabelled, 0 kept (a person's --keep), 2 declined", R.summary(dry))
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        lines = self.assert_manifest_lines(done["manifest"])
        by = {(l["action"], l["new_key"]): l for l in lines}
        self.assertEqual(list(by[("relabelled", NJ_D)])[:4], ["path", "old_key", "new_key", "action"])
        declined = by[("declined", NJ_D + "_2")]
        self.assertEqual({k: declined[k] for k in ("path", "old_key", "action", "reason", "rule", "vote")},
                         {"path": "country:us/state:nj/sessions/222/bills/A4071", "old_key": NJ, "action": "declined",
                          "reason": "ambiguous", "rule": "added_part", "vote": "ambiguous"})
        self.assertEqual(list(declined)[:6], ["path", "old_key", "new_key", "action", "reason", "note"])
        # The declined pairs stay pending, for a person to decide later, but a second run doesn't write them again.
        self.assertEqual(sorted(p["new_key"] for ps in R.pending(self.repo).values() for p in ps), [NJ_D, NJ_D + "_2"])
        git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual((len(again["declined"]), again["manifest_lines"], again.get("commit")), (2, [], None))
        self.assertEqual(len(R.renames_file(self.repo)), 3)  # the renames file is unchanged

    def test_a_decline_is_written_again_when_its_reason_changes_back(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        reasons = []
        for n, scraped in enumerate((["S9999_other"], [NJ, NJ_D], ["S9999_other"])):  # A, B (old key still scraped), A again
            for f in self.scrape.iterdir():
                f.unlink()
            self.scraped(*scraped)
            done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(n))
            reasons.append([l["reason"] for l in L.read_lines(self.repo / done["manifest"])])
            git(self.repo, "push", "-q", "origin", "main")
        self.assertEqual(reasons, [["new_key_not_scraped"], ["old_key_still_scraped"], ["new_key_not_scraped"]])
        self.assertIsNone(R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(3)).get("commit"))  # A again: nothing new

    def test_a_manifest_line_the_auditor_cant_read_stops_the_run(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        (self.repo / R.MANIFEST_DIR).mkdir(parents=True)
        (self.repo / R.MANIFEST_DIR / "2027-01-01-vote-keys-abcdef0.jsonl").write_text(
            json.dumps({"path": S1379, "old_key": NJ, "new_key": NJ_D}) + "\n")  # no action
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape)
        self.assertIn("line 1 can't be read", str(e.exception))

    def test_a_run_with_only_declined_pairs_writes_them(self):
        self.nights([vote(NJ, rows=X)], [vote(NJ_D, rows=X), vote(NJ_D + "_2", rows=X)])
        self.publish()
        self.scraped(NJ_D, NJ_D + "_2")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual([l["reason"] for l in self.assert_manifest_lines(done["manifest"])], ["ambiguous", "ambiguous"])
        self.assertEqual(len(self.votes()), 3)  # no log line changed

    def test_opt_in_extras_are_left_out_of_the_manifest(self):
        nc_old, nc_new = "[S]-401", "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/S/401"
        self.nights([vote(nc_old, start="2025-06-25T02:38:00-04:00")], [vote(nc_new, start="2025-06-25T14:38:00-04:00")])
        self.publish()
        self.scraped(nc_new)
        shown = R.run(self.repo, self.scrape, extra=True)
        self.assertEqual([p["code"] for p in shown["declined"]], ["extra_rule"])
        self.assertEqual(shown["manifest_lines"], [])

    def test_seeded_lines_carry_the_rename_night_not_the_run_time(self):
        seed = Seed("test_a_rename_night_is_seeded_and_relabelled_in_one_commit")
        seed.setUp()
        try:
            seed.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
            seed.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28-05:00")  # an offset: the line still says Z
            seed.publish()
            done = R.run(seed.repo, None, apply=True, auditor_ready=True, seed_from=seed.scraper)
            self.repo = seed.repo
            self.assert_renames_lines({"2026-12-16T05:43:28Z"})
            self.assertEqual([l["action"] for l in self.assert_manifest_lines(done["manifest"])], ["relabelled"])
        finally:
            seed.tearDown()


class Keep(Repo):
    """A person's --keep: pairs that are not renames, written as "kept"; it also decides an ambiguous group."""

    def ambiguous(self):
        self.nights([vote(NJ, rows=X)], [vote(NJ_D, rows=X), vote(NJ_D + "_2", rows=X)])
        self.publish()
        self.scraped(NJ_D, NJ_D + "_2")

    def keep_file(self, *lines):
        path = Path(self._tmp.name) / "keep.jsonl"
        path.write_text("".join(json.dumps(line) + "\n" for line in lines), encoding="utf-8")
        return path

    def test_keeping_all_but_one_candidate_decides_an_ambiguous_group(self):
        self.ambiguous()
        first_id = self.log()[0]["id"]
        keep = self.keep_file({"path": S1379, "old_key": NJ, "new_key": NJ_D + "_2", "note": "a second roll call that day"})
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=keep)
        lines = L.read_lines(self.repo / done["manifest"])
        self.assertEqual([(l["new_key"], l["action"], l.get("reason")) for l in lines],
                         [(NJ_D, "relabelled", None), (NJ_D + "_2", "kept", "person_separate")])
        self.assertEqual(list(lines[1])[:6], ["path", "old_key", "new_key", "action", "reason", "note"])
        self.assertEqual(lines[1]["note"], "a second roll call that day")
        self.assertIn(f"a person kept the other candidate(s) ({NJ_D + '_2'}); this one is the only one left", lines[0]["note"])
        self.assertEqual(len(self.votes()), 2)  # the old vote and the chosen key are one; _2 stays its own
        self.assertEqual({l["vote_event"]["dedupe_key"] for l in self.log() if l["id"] == first_id}, {NJ_D})
        self.assertEqual(R.pending(self.repo), {})
        self.assertEqual(git(self.repo, "log", "-1", "--format=%s"),
                         "Relabel 1 renamed vote key(s), one time (1 kept as their own roll calls by a person)")

    def test_a_person_keeps_a_pair_that_is_not_a_rename(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        before = (self.bill() / L.VOTE_EVENT_LOG_FILE).read_bytes()
        keep = self.keep_file({"path": S1379, "old_key": NJ, "new_key": NJ_D, "reason": "checked_at_source"})
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=keep)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((line["action"], line["reason"], "note" in line), ("kept", "checked_at_source", False))
        self.assertEqual((self.bill() / L.VOTE_EVENT_LOG_FILE).read_bytes(), before)  # no log line changed
        self.assertEqual(git(self.repo, "show", "--name-only", "--format=", "HEAD").splitlines(), [done["manifest"]])
        self.assertEqual(R.pending(self.repo), {})

    def test_a_pair_declined_in_one_run_is_decided_in_a_later_one(self):
        self.ambiguous()
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(0))
        self.assertEqual([l["action"] for l in L.read_lines(self.repo / first["manifest"])], ["declined", "declined"])
        git(self.repo, "push", "-q", "origin", "main")
        keep = self.keep_file({"path": S1379, "old_key": NJ, "new_key": NJ_D + "_2"})
        with self.assertRaises(SystemExit) as e:  # one manifest per UTC day
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=keep, now=day(0))
        self.assertIn("was written today (UTC)", str(e.exception))
        self.assertIn("--apply refuses until 00:00 UTC", R.summary(R.run(self.repo, self.scrape, keep=keep, now=day(0))))
        later = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=keep, now=day(1))
        self.assertNotEqual(later["manifest"], first["manifest"])
        self.assertEqual(sorted(l["action"] for l in L.read_lines(self.repo / later["manifest"])), ["kept", "relabelled"])
        self.assertEqual(R.pending(self.repo), {})

    def test_a_choice_holds_when_the_chosen_candidate_can_only_be_relabelled_in_a_later_run(self):
        # The reviewer's repro: run 1 keeps _2 while the chosen key isn't scraped yet, so it is declined that run.
        self.nights([vote(NJ)], [vote(NJ_D), vote(NJ_D + "_2")])
        self.publish()
        self.scraped(NJ_D + "_2")
        keep = self.keep_file({"path": S1379, "old_key": NJ, "new_key": NJ_D + "_2"})
        one = R.run(self.repo, self.scrape, apply=True, keep=keep, auditor_ready=True, now=day(0))
        self.assertEqual([(l["new_key"], l["action"], l.get("reason")) for l in one["manifest_lines"]],
                         [(NJ_D + "_2", "kept", "person_separate"), (NJ_D, "declined", "new_key_not_scraped")])
        self.assertEqual(one["manifest_lines"][1]["note"], "the new key isn't in the current scrape (a person kept the "
                         f"other candidate(s) ({NJ_D + '_2'}); this one stays unrelabelled)")
        git(self.repo, "push", "-q", "origin", "main")
        # The data reviewer's order: run again without the keep file, the chosen key still not scraped. No stale
        # "ambiguous" line: the earlier keep still decides the group, and the same reason isn't written twice.
        again = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(1))
        self.assertEqual(([p["code"] for p in again["declined"]], again["manifest_lines"], again.get("commit")),
                         (["new_key_not_scraped"], [], None))
        git(self.repo, "push", "-q", "origin", "main")
        for f in self.scrape.iterdir():
            f.unlink()
        self.scraped(NJ_D, NJ_D + "_2")
        two = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2))  # no keep file: the earlier keep decides the group
        self.assertEqual([(l["new_key"], l["action"]) for l in two["manifest_lines"]], [(NJ_D, "relabelled")])
        self.assertEqual(two["manifest_lines"][0]["note"],
                         f"a person kept the other candidate(s) ({NJ_D + '_2'}); this one is the only one left")
        self.assertEqual(len(self.votes()), 2)
        self.assertEqual(R.pending(self.repo), {})

    def test_keep_refuses_a_pair_that_isnt_pending_and_a_reason_that_isnt_a_code(self):
        self.ambiguous()
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, keep=self.keep_file({"path": S1379, "old_key": NJ, "new_key": "nope"}))
        self.assertIn("aren't pending", str(e.exception))
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, keep=self.keep_file({"path": S1379, "old_key": NJ, "new_key": NJ_D, "reason": "Not a code"}))
        self.assertIn("a code", str(e.exception))


class Decide(Repo):
    """A person's --decide: an old key K that named two real roll calls, one line of it the two glued together."""
    K = "S1270_upper_Reported_out_of_Senate_committee_with_amendments_SBA"
    D, D2 = K + "_2026-06-24", K + "_2026-06-28"
    PATH = "country:us/state:nj/sessions/222/bills/S1270"

    def glued(self, d2_id="B"):
        """S1270's shape: K's 06-24 vote (line 1), K's glued 26-0 line under a second id (line 2), then the rename
        night's D2 (06-28) and D (06-24). The renames file notes (K, D) only, as the nightly did."""
        one = [{"option": "yes", "value": 13}, {"option": "no", "value": 0}]
        two = [{"option": "yes", "value": 26}, {"option": "no", "value": 0}]
        def line(i, key, counts, start, seen):
            return {"id": i, "first_seen": seen, "chamber": "upper",
                    "vote_event": {**vote(key, counts=counts, start=start), "bill_identifier": "S1270"}, "bill_id": "S1270"}
        night = "2026-12-16T00:43:28Z"
        lines = [line("A", self.K, one, "2026-06-24T04:00:00+00:00", "2026-06-30T10:57:52+00:00"),
                 line("A~17d6afa1", self.K, two, "2026-06-24T04:00:00+00:00", "2026-08-09T05:09:17+00:00"),
                 line(d2_id, self.D2, one, "2026-06-28T04:00:00+00:00", night),
                 line("A~eb4c5f29", self.D, one, "2026-06-24T04:00:00+00:00", night)]
        (self.bill("S1270") / L.VOTE_EVENT_LOG_FILE).write_text("".join(L.dumps(l) + "\n" for l in lines), encoding="utf-8")
        (self.repo / R.RENAMES).parent.mkdir(parents=True, exist_ok=True)
        with open(self.repo / R.RENAMES, "a", encoding="utf-8") as f:
            f.write(json.dumps({"path": self.PATH, "old_key": self.K, "new_key": self.D, "new_keys": [self.D], "rule": "added_day",
                                "vote": "identical", "night": night, "old_ids": ["A", "A~17d6afa1"]}) + "\n")
        self.publish()
        self.scraped(self.D, self.D2)

    def decision(self, **change):
        d = {"path": self.PATH, "old_key": self.K, "relabel_to": self.D, "keep": [self.D2], "superseded": [2],
             "reason": "glued_two_roll_calls", "note": "two real roll calls; line 2 glued them", "checked": "live-2027-01-01"}
        d.update(change)
        path = Path(self._tmp.name) / "decisions.jsonl"
        path.write_text(json.dumps(d) + "\n", encoding="utf-8")
        return path

    def test_the_old_key_becomes_the_chosen_key_under_one_id_and_the_other_stays_its_own(self):
        self.glued()
        before = L.read_lines(self.bill("S1270") / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual([p["code"] for p in R.run(self.repo, self.scrape)["declined"]], ["old_key_two_ids"])
        with self.assertRaises(SystemExit):  # a bare --keep can't keep (K, D2): it isn't pending
            R.run(self.repo, self.scrape, keep=self._keep_d2())
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())
        after = self.log("S1270")
        key = lambda l: L._dedupe_key(l["vote_event"])
        self.assertEqual([(key(l), l["id"]) for l in after],
                         [(self.D, "A"), (self.D, "A"), (self.D2, "B"), (self.D, "A")])
        for x, y in zip(before, after):  # only dedupe_key and id change
            self.assertEqual({**x, "id": None, "vote_event": {**x["vote_event"], "dedupe_key": None}},
                             {**y, "id": None, "vote_event": {**y["vote_event"], "dedupe_key": None}})
        votes = self.votes("S1270")
        self.assertEqual(sorted((L._dedupe_key(v), v["counts"][0]["value"]) for v in votes), [(self.D, 13), (self.D2, 13)])
        rel, kept = L.read_lines(self.repo / done["manifest"])
        self.assertEqual({k: rel[k] for k in ("old_key", "new_key", "action", "decided_by", "superseded_lines", "superseded_reason", "checked", "id")},
                         {"old_key": self.K, "new_key": self.D, "action": "relabelled", "decided_by": "person", "superseded_lines": [2],
                          "superseded_reason": "glued_two_roll_calls", "checked": "live-2027-01-01", "id": "A"})
        self.assertEqual((rel["relabelled_lines"], rel["reided_lines"]), ([1, 2], [{"line": 2, "old_id": "A~17d6afa1"}, {"line": 4, "old_id": "A~eb4c5f29"}]))
        self.assertEqual({k: kept[k] for k in ("new_key", "action", "reason", "decided_by", "id", "reided_lines")},
                         {"new_key": self.D2, "action": "kept", "reason": "person_separate", "decided_by": "person", "id": "B", "reided_lines": []})
        self.assertEqual(list(rel)[:4], ["path", "old_key", "new_key", "action"])
        self.assertEqual((rel["rule"], "rule" in kept, kept["night"]), ("added_day", False, "2026-12-16T00:43:28Z"))
        self.assertEqual(R.pending(self.repo), {})
        self.assertIn("Relabel 1 old key(s) a person decided, one time (1 kept", git(self.repo, "log", "-1", "--format=%s"))
        git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(5))
        self.assertEqual((len(again["already_decided"]), again["manifest_lines"], again.get("commit")), (1, [], None))

    def test_no_keep_and_nothing_superseded_relabels_every_old_key_line(self):
        # NC's SB378 shape, as decided: every K line (both ids) goes to D under K's oldest id; nothing kept.
        self.glued()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(keep=[], superseded=[]))
        key = lambda l: L._dedupe_key(l["vote_event"])
        self.assertEqual([(key(l), l["id"]) for l in self.log("S1270")], [(self.D, "A"), (self.D, "A"), (self.D2, "B"), (self.D, "A")])
        self.assertEqual((done["decided"][0]["votes_before"], done["decided"][0]["votes_after"]), (3, 2))
        self.assertEqual(R.shared_ids(self.log("S1270"), [self.D, self.D2]), [])
        [rel] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((rel["action"], rel["superseded_lines"], rel["relabelled_lines"]), ("relabelled", [], [1, 2]))
        self.assertEqual(R.pending(self.repo), {})

    def rescrape(self, *keys):
        for f in self.scrape.iterdir():
            f.unlink()
        self.scraped(*keys)

    def assert_refused(self, because, **run):
        head = git(self.repo, "rev-parse", "HEAD")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, **run)
        self.assertIn("--decide refused (nothing written)", str(e.exception))
        self.assertIn(because, str(e.exception))
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-parse", "HEAD")), ("", head))

    def test_a_decision_is_checked_against_the_current_scrape(self):
        self.glued()
        self.rescrape(self.K, self.D, self.D2)  # K still scraped: the next nightly would bring it back
        self.assert_refused("the old key is still in the current scrape", decide=self.decision())
        self.rescrape(self.D)  # a kept key that isn't scraped
        self.assert_refused(f"{self.D2} isn't in the current scrape", decide=self.decision())
        self.rescrape(self.D2)
        self.assert_refused(f"{self.D} isn't in the current scrape", decide=self.decision())
        self.rescrape(self.D, self.D2)
        self.assertEqual(len(R.run(self.repo, self.scrape, decide=self.decision())["decided"]), 1)

    def test_a_keep_of_the_decided_old_key_is_refused(self):
        self.glued()
        keep = Path(self._tmp.name) / "keep-d.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": self.K, "new_key": self.D}) + "\n")
        self.assert_refused("--keep also names", decide=self.decision(), keep=keep)

    def test_a_pending_pair_of_the_old_key_outside_the_decision_is_refused(self):
        self.glued()
        with open(self.repo / R.RENAMES, "a", encoding="utf-8") as f:  # (K, D2) pending too
            f.write(json.dumps({"path": self.PATH, "old_key": self.K, "new_key": self.D2, "new_keys": [self.D2], "rule": "added_day",
                                "vote": "identical", "night": "2026-12-16T00:43:28Z", "old_ids": ["A"]}) + "\n")
        git(self.repo, "commit", "-qam", "renames")
        git(self.repo, "push", "-q", "origin", "main")
        self.assert_refused(f"the pending pair {self.K} -> {self.D2} isn't in the decision", decide=self.decision(keep=[]))
        self.assertEqual(len(R.run(self.repo, self.scrape, decide=self.decision())["decided"]), 1)  # in keep: fine

    def test_superseded_may_not_name_a_line_twice(self):
        self.glued()
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, decide=self.decision(superseded=[2, 2]))
        self.assertIn("names a line twice", str(e.exception))

    def test_the_fresh_id_always_has_the_key_in_its_hash(self):
        line = {"id": "x", "vote_event": vote(self.D2, start="2026-06-28T04:00:00+00:00")}
        twin = {"id": "x", "vote_event": vote(self.D2 + "_2", start="2026-06-28T04:00:00+00:00")}
        plain = L.legacy_vote_id(line["vote_event"])
        fresh = R._fresh_id(line, set())
        self.assertTrue(fresh.startswith(plain + "~"))  # even when the plain id is free
        self.assertNotEqual(fresh, R._fresh_id(twin, set()))  # identical votes, other keys: other ids
        writer = {"id": plain}
        L._unique_id(writer, {plain}, L.vote_keys(line["vote_event"]))
        self.assertNotEqual(fresh, writer["id"])  # not the writer's id for an identical new vote
        self.assertEqual(fresh, R._fresh_id(line, set()))  # the same on every run
        self.assertNotEqual(R._fresh_id(line, {fresh}), fresh)

    def test_the_summary_says_a_decisions_kept_lines_are_a_persons_decision(self):
        self.glued()
        self.assertIn("1 kept (a person's decision)", R.summary(R.run(self.repo, self.scrape, decide=self.decision())))

    def _keep_d2(self):
        path = Path(self._tmp.name) / "keep.jsonl"
        path.write_text(json.dumps({"path": self.PATH, "old_key": self.K, "new_key": self.D2}) + "\n")
        return path

    def test_a_kept_key_that_would_share_an_id_gets_a_fresh_one(self):
        self.glued(d2_id="A")  # D2 under K's oldest id, which D takes
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())
        after = self.log("S1270")
        d2 = [l["id"] for l in after if L._dedupe_key(l["vote_event"]) == self.D2]
        self.assertEqual(len(d2), 1)
        self.assertRegex(d2[0], r"^20260628T040000Z\.vote_event\.pass\.upper(~[0-9a-f]{8})?$")
        self.assertNotIn(d2[0], {l["id"] for l in after if L._dedupe_key(l["vote_event"]) != self.D2})
        self.assertEqual(R.shared_ids(after, [self.D, self.D2]), [])
        kept = L.read_lines(self.repo / done["manifest"])[1]
        self.assertEqual((kept["id"], kept["reided_lines"]), (d2[0], [{"line": 3, "old_id": "A"}]))
        self.assertEqual(len(self.votes("S1270")), 2)

    def test_the_fresh_id_differs_from_one_the_writers_hash_would_repeat(self):
        line = {"id": "x", "vote_event": vote(self.D2, start="2026-06-28T04:00:00+00:00")}
        plain = L.legacy_vote_id(line["vote_event"])
        twin = {"id": plain}
        L._unique_id(twin, {plain}, L.vote_keys(line["vote_event"]))  # what the writer gives an identical vote
        fresh = R._fresh_id(line, {plain, twin["id"]})
        self.assertNotIn(fresh, {plain, twin["id"]})
        self.assertTrue(fresh.startswith(plain + "~"))

    def test_each_check_refuses_the_whole_run(self):
        self.glued()
        cases = [({"superseded": [3]}, "superseded line 3 isn't under the old key"),
                 ({"keep": [self.D]}, "must be distinct keys"),
                 ({"relabel_to": self.K + "_2026-01-01"}, "has no lines under this bill"),
                 ({"keep": [self.K + "_x"]}, "has no lines under this bill"),
                 ({"path": "country:us/state:nj/sessions/222/bills/S9999"}, "no such bill"),
                 ({"reason": "Glued"}, "reason must be a code"),
                 ({"superseded": ["2"]}, "superseded must be a list of line numbers")]
        for change, why in cases:
            with self.subTest(change=change):
                with self.assertRaises(SystemExit) as e:
                    R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(**change))
                self.assertIn(why, str(e.exception))
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-list", "--count", "origin/main..HEAD")), ("", "0"))

    def test_a_decision_for_a_key_already_relabelled_or_in_another_pair_is_refused(self):
        self.glued()
        (self.repo / R.MANIFEST_DIR).mkdir(parents=True)
        (self.repo / R.MANIFEST_DIR / "2026-12-31-vote-keys-abcdef0.jsonl").write_text(json.dumps(
            {"path": self.PATH, "old_key": "S1270_other", "new_key": self.D, "action": "relabelled"}) + "\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "an earlier relabel")
        git(self.repo, "push", "-q", "origin", "main")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, decide=self.decision())
        self.assertIn("is already relabelled", str(e.exception))
        with self.assertRaises(SystemExit) as e:  # a kept line for K is another pair's decision
            (self.repo / R.MANIFEST_DIR / "2026-12-31-vote-keys-abcdef0.jsonl").write_text(json.dumps(
                {"path": self.PATH, "old_key": self.K, "new_key": self.K + "_other", "action": "kept", "reason": "person_separate"}) + "\n")
            R.run(self.repo, self.scrape, decide=self.decision())
        self.assertIn("conflicts with kept", str(e.exception))

    def test_an_old_key_line_after_the_chosen_keys_first_line_is_refused(self):
        self.glued()
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        lines.append({**lines[0], "first_seen": "2026-12-20T00:00:00Z"})  # K came back after the rename
        path.write_text("".join(L.dumps(l) + "\n" for l in lines), encoding="utf-8")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, decide=self.decision())
        self.assertIn("the old key has lines after relabel_to's first line", str(e.exception))

    def test_a_line_that_doesnt_round_trip_refuses_the_whole_run(self):
        self.glued()
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        raw = path.read_text().splitlines()
        raw[0] = json.dumps(json.loads(raw[0]), separators=(",", ":"))
        path.write_text("\n".join(raw) + "\n")
        git(self.repo, "commit", "-qam", "respaced")
        git(self.repo, "push", "-q", "origin", "main")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, decide=self.decision())
        self.assertIn("doesn't round-trip", str(e.exception))

    def _note(self, **pair):
        with open(self.repo / R.RENAMES, "a", encoding="utf-8") as f:
            f.write(json.dumps({"path": self.PATH, "old_key": self.K, "rule": "added_day", "vote": "identical",
                                "night": "2026-12-16T00:43:28Z", "old_ids": ["A"], **pair}) + "\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-qm", "renames")
        git(self.repo, "push", "-q", "origin", "main")

    def test_an_apply_waits_while_the_log_alone_finds_a_pair_nothing_notes(self):
        # Deciding first would mark the night relabelled, and a relabelled night is never seeded: its other
        # pairs would stay doubled. So any --apply waits for the seed (Seed has the seed-and-decide run).
        self.glued()
        (self.repo / R.RENAMES).unlink()
        git(self.repo, "commit", "-qam", "no renames file: the night wasn't seeded")
        git(self.repo, "push", "-q", "origin", "main")
        head = git(self.repo, "rev-parse", "HEAD")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())
        self.assertIn("the log alone finds 1 likely rename(s) that neither", str(e.exception))
        self.assertIn("on night(s) 2026-12-16T00:43:28Z: seed them in this run", str(e.exception))
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-parse", "HEAD")), ("", head))
        self.assertEqual(len(R.run(self.repo, self.scrape, decide=self.decision())["log_only_unseeded"]), 1)  # a dry run reports
        self._note(new_key=self.D, new_keys=[self.D])  # once noted, the decision applies
        self.assertEqual(len(R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())["decided"]), 1)

    def test_a_pair_kept_earlier_with_keep_can_be_decided_later(self):
        # A4071's run 1 kept (K, D2) with --keep; run 2's decision keeps the same key: it agrees, and the kept
        # line isn't written twice.
        self.glued()
        self._note(new_key=self.D2, new_keys=[self.D2])
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=self._keep_d2(), now=day(1))
        self.assertEqual([l["action"] for l in L.read_lines(self.repo / first["manifest"])], ["kept", "declined"])
        git(self.repo, "push", "-q", "origin", "main")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(2))
        self.assertEqual([(l["new_key"], l["action"]) for l in L.read_lines(self.repo / done["manifest"])], [(self.D, "relabelled")])
        self.assertEqual(len(self.votes("S1270")), 2)
        git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(3))
        self.assertEqual((len(again["already_decided"]), again["manifest_lines"]), (1, []))

    def test_a_key_kept_earlier_whose_id_the_decision_changes_gets_a_kept_line_again(self):
        self.glued(d2_id="A")  # D2 under K's oldest id, which D takes: D2 needs a fresh id
        self._note(new_key=self.D2, new_keys=[self.D2])
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, keep=self._keep_d2(), now=day(1))
        git(self.repo, "push", "-q", "origin", "main")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(2))
        rel, kept = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((rel["action"], kept["action"], kept["new_key"], kept["reided_lines"]),
                         ("relabelled", "kept", self.D2, [{"line": 3, "old_id": "A"}]))
        self.assertEqual(R.shared_ids(self.log("S1270"), [self.D, self.D2]), [])

    def test_a_pending_pair_whose_new_key_has_no_lines_left_can_be_kept_by_the_decision(self):
        # (K, X) pending, X since relabelled on to another key: keep X, and it gets a kept line alone.
        self.glued()
        gone = self.K + "_gone"
        self._note(new_key=gone, new_keys=[gone])
        self.assert_refused(f"the pending pair {self.K} -> {gone} isn't in the decision", decide=self.decision())
        # a key with no lines that isn't a pair of K's is still refused
        self.assert_refused(f"{self.K}_never has no lines under this bill", decide=self.decision(keep=[self.D2, gone, self.K + "_never"]))
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(keep=[self.D2, gone]))
        lines = {l["new_key"]: l for l in L.read_lines(self.repo / done["manifest"])}
        self.assertEqual((lines[gone]["action"], lines[gone]["id"], lines[gone]["reided_lines"]), ("kept", None, []))
        self.assertIn("no lines under this key now", lines[gone]["note"])
        self.assertEqual(R.pending(self.repo), {})
        self.assertEqual(len(self.votes("S1270")), 2)

    def test_an_old_key_whose_first_id_another_key_has_is_refused(self):
        self.glued()
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        other = {**lines[0], "vote_event": {**lines[0]["vote_event"], "dedupe_key": "S1270_upper_other"}}
        path.write_text("".join(L.dumps(l) + "\n" for l in [other, *lines]), encoding="utf-8")
        git(self.repo, "commit", "-qam", "another key under A")
        git(self.repo, "push", "-q", "origin", "main")
        self.assert_refused("the old key's first id A is also another key's", decide=self.decision(superseded=[3]))

    def test_a_kept_key_under_two_ids_is_refused(self):
        self.glued()
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        lines.append({**lines[2], "id": "B2", "first_seen": "2026-12-17T00:43:28Z"})
        path.write_text("".join(L.dumps(l) + "\n" for l in lines), encoding="utf-8")
        git(self.repo, "commit", "-qam", "D2 under a second id")
        git(self.repo, "push", "-q", "origin", "main")
        self.assert_refused(f"the kept key {self.D2}'s lines are under more than one id", decide=self.decision())

    def test_a_decision_that_doesnt_drop_readers_by_one_is_refused(self):
        self.glued()
        unchanged = lambda lines, d: ([dict(l) for l in lines], {"id": "A", "relabelled_lines": [], "reided_lines": [], "kept": {}})
        with mock.patch.object(R, "decided", unchanged):
            self.assert_refused("not one fewer per pair and decision", decide=self.decision())

    def test_two_decisions_in_one_bill_apply_together(self):
        # A4071's shape: a lower and an upper old key in one bill, each glued, each with a _2 kept.
        self.glued()
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        k2 = "S1270_lower_MOTION_TAB_MOTION"
        swap = lambda l, key, i: {**l, "id": i, "chamber": "lower", "vote_event": {**l["vote_event"], "dedupe_key": key,
                                                                                    "organization": '~{"classification": "lower"}'}}
        mine = [swap(lines[0], k2, "L"), swap(lines[1], k2, "L~1"), swap(lines[2], k2 + "_2026-06-28", "M"),
                swap(lines[3], k2 + "_2026-06-24", "L~2")]
        path.write_text("".join(L.dumps(l) + "\n" for l in [*lines, *mine]), encoding="utf-8")
        self._note(old_key=k2, new_key=k2 + "_2026-06-24", new_keys=[k2 + "_2026-06-24"], old_ids=["L", "L~1"])
        self.scraped(self.D, self.D2, k2 + "_2026-06-24", k2 + "_2026-06-28")
        second = {"path": self.PATH, "old_key": k2, "relabel_to": k2 + "_2026-06-24", "keep": [k2 + "_2026-06-28"],
                  "superseded": [6], "reason": "glued_two_roll_calls"}
        both = self.decision()
        both.write_text(both.read_text() + json.dumps(second) + "\n", encoding="utf-8")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=both)
        self.assertEqual(sorted((l["old_key"], l["new_key"], l["action"]) for l in L.read_lines(self.repo / done["manifest"])),
                         sorted([(self.K, self.D, "relabelled"), (self.K, self.D2, "kept"),
                                 (k2, k2 + "_2026-06-24", "relabelled"), (k2, k2 + "_2026-06-28", "kept")]))
        self.assertEqual((done["decided"][-1]["votes_before"], done["decided"][-1]["votes_after"]), (6, 4))
        self.assertEqual(R.shared_ids(self.log("S1270"), [self.D, self.D2, k2 + "_2026-06-24", k2 + "_2026-06-28"]), [])

    def test_a_plain_pair_that_doesnt_round_trip_doesnt_block_a_decision_in_its_bill(self):
        self.glued()
        self.nights([dict(vote(NJ), bill_identifier="S1270")], [dict(vote(NJ_D), bill_identifier="S1270")], name="S1270")
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        raw = path.read_text().splitlines()
        at = next(i for i, r in enumerate(raw) if f'"{NJ}"' in r)
        raw[at] = json.dumps(json.loads(raw[at]), separators=(",", ":"))  # the plain pair's old line
        path.write_text("\n".join(raw) + "\n")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "another rename in S1270, respaced")
        git(self.repo, "push", "-q", "origin", "main")
        self.scraped(self.D, self.D2, NJ_D)
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())
        self.assertEqual([(p["old_key"], p["code"]) for p in done["declined"]], [(NJ, "no_round_trip")])
        self.assertEqual(len(done["decided"]), 1)
        self.assertEqual(path.read_text().splitlines()[at], raw[at])  # the plain pair's line is untouched

    def test_an_old_key_line_of_another_day_left_as_the_chosen_key_warns(self):
        self.glued()
        quiet = R.run(self.repo, self.scrape, decide=self.decision())
        self.assertNotIn("decision_warnings", quiet)
        loud = R.run(self.repo, self.scrape, decide=self.decision(superseded=[]))  # line 2 is 06-24 too: still quiet
        self.assertNotIn("decision_warnings", loud)
        path = self.bill("S1270") / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        lines[1]["vote_event"]["start_date"] = "2026-06-28T04:00:00+00:00"  # the glued line is the 06-28 vote's
        path.write_text("".join(L.dumps(l) + "\n" for l in lines), encoding="utf-8")
        git(self.repo, "commit", "-qam", "line 2 of 06-28")
        git(self.repo, "push", "-q", "origin", "main")
        warned = R.run(self.repo, self.scrape, decide=self.decision(superseded=[]))
        self.assertEqual(len(warned["decision_warnings"]), 1)
        self.assertIn("old-key line(s) [2], not superseded, are votes of another day", R.summary(warned))

    def test_a_decide_run_after_the_relabel_needs_the_flag(self):
        # #693's two-step path: the relabel commit, then --decide in a second commit that edits the logs again.
        self.glued()
        self.nights([vote(NJ)], [vote(NJ_D)])
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "a plain rename")
        git(self.repo, "push", "-q", "origin", "main")
        self.scraped(self.D, self.D2, NJ_D)
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(1))
        self.assertEqual(len(first["accepted"]), 1)
        git(self.repo, "push", "-q", "origin", "main")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(2))
        self.assertIn("--relabel-again", str(e.exception))
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(2),
                     relabel_again=True)
        self.assertEqual(len(done["decided"]), 1)

    def test_a_decision_rerun_after_its_old_key_was_settled_does_nothing(self):
        self.glued()
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(1))
        (self.repo / R.MANIFEST_DIR / "2027-01-04-vote-keys-abcdef0.jsonl").write_text(json.dumps(
            {"path": self.PATH, "old_key": self.K, "new_key": self.D, "action": "relabelled", "settles_return": True,
             "night": "2026-12-20T10:00:00Z"}) + "\n")
        git(self.repo, "add", "-A"); git(self.repo, "commit", "-qm", "a settle"); git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision(), now=day(5))
        self.assertEqual((len(again["already_decided"]), again["manifest_lines"]), (1, []))
        self.assertNotIn(R._instant("2026-12-20T10:00:00Z"), R.relabelled_nights(self.repo))  # a settle's night isn't one

    def test_a_decision_and_a_plain_rename_in_one_bill_apply_together(self):
        self.glued()
        self.nights([dict(vote(NJ), bill_identifier="S1270")], [dict(vote(NJ_D), bill_identifier="S1270")], name="S1270")
        git(self.repo, "add", "-A")
        git(self.repo, "commit", "-q", "-m", "another rename in S1270")
        git(self.repo, "push", "-q", "origin", "main")
        self.scraped(self.D, self.D2, NJ_D)
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, decide=self.decision())
        self.assertEqual(sorted((l["new_key"], l["action"]) for l in L.read_lines(self.repo / done["manifest"])),
                         sorted([(NJ_D, "relabelled"), (self.D, "relabelled"), (self.D2, "kept")]))
        self.assertEqual(len(self.votes("S1270")), 3)


class Returns(Repo):
    """An old key the scraper sent again after the relabel: the nightly logged it in vote_key_returns.jsonl (#699),
    and this tool settles it, by relabelling it again (a second relabel commit: --relabel-again) or a --keep."""
    PATH = "country:us/state:nj/sessions/222/bills/S1379"

    def back(self, votes, seen):
        """One later night through the nightly writer, with the relabelled map, as BillGuards runs it."""
        guards = G.BillGuards(self.repo / ".windycivi" / "errors", "nj", seen)
        found = []
        L.append_votes(self.bill(), [L.vote_event_line(v, seen) for v in votes], "nj", findings=found,
                       relabelled=guards.relabelled)
        guards.vote_keys = found
        with contextlib.redirect_stdout(io.StringIO()):
            guards.finish()

    def returns(self):
        path = self.repo / R.RETURNS
        return [json.loads(l) for l in path.read_text().split("\n") if l] if path.exists() else []

    def relabelled_then_back(self, counts=None):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(1))
        git(self.repo, "push", "-q", "origin", "main")
        self.back([vote(NJ_D), vote(NJ, counts=counts)],  # default: the same vote as NJ_D
                  "2026-12-20T10:00:00+00:00")
        self.publish()
        [r] = self.returns()
        self.assertEqual((r["old_key"], r["new_key"], r["night"], r["vote"]),
                         (NJ, NJ_D, "2026-12-20T10:00:00Z", "differs" if counts else "identical"))
        self.assertEqual(len(self.votes()), 2)  # read twice until settled

    def test_a_return_is_relabelled_again_only_with_the_flag(self):
        self.relabelled_then_back()
        head = git(self.repo, "rev-parse", "HEAD")
        waiting = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2))  # no flag: left open
        self.assertEqual(([r["code"] for r in waiting["returns_declined"]], waiting["manifest_lines"], waiting.get("commit")),
                         (["waiting_relabel_again"], [], None))
        self.assertIn("only with --relabel-again, on Tamara's own typed OK", R.summary(waiting))
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-parse", "HEAD")), ("", head))
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual({k: line[k] for k in ("old_key", "new_key", "action", "settles_return", "rule", "night", "vote")},
                         {"old_key": NJ, "new_key": NJ_D, "action": "relabelled", "settles_return": True, "rule": "returned",
                          "night": "2026-12-20T10:00:00Z", "vote": "identical"})
        log = self.log()
        self.assertEqual({(L._dedupe_key(l["vote_event"]), l["id"]) for l in log}, {(NJ_D, log[0]["id"])})
        self.assertEqual(line["relabelled_lines"], [3])
        self.assertEqual(len(self.votes()), 1)
        self.assertEqual(R.unsettled_returns(self.repo, self.returns()), [])
        self.assertEqual(G.read_relabelled(self.repo / R.MANIFEST_DIR), {self.PATH: {NJ: NJ_D}})
        self.assertIn("Relabel 1 returned old vote key(s) again", git(self.repo, "log", "-1", "--format=%s"))
        git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, self.scrape, now=day(3))
        self.assertEqual((again["returns"], again["manifest_lines"]), ([], []))

    def test_a_kept_return_writes_only_a_manifest_line_and_needs_no_flag(self):
        self.relabelled_then_back()
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": NJ, "new_key": NJ_D, "note": "a second roll call"}) + "\n")
        before = self.log()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), keep=keep)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((line["action"], line["settles_return"], line["night"], line["reason"]),
                         ("kept", True, "2026-12-20T10:00:00Z", "person_separate"))
        self.assertEqual(self.log(), before)
        self.assertEqual(sorted(git(self.repo, "diff", "--name-only", "HEAD~1", "HEAD").splitlines()), [done["manifest"]])
        self.assertEqual(R.unsettled_returns(self.repo, self.returns()), [])
        self.assertEqual(G.read_relabelled(self.repo / R.MANIFEST_DIR), {})  # the nightly stops flagging K

    def test_the_relabels_own_line_never_settles_a_return(self):
        self.relabelled_then_back()
        self.assertEqual(len(R.unsettled_returns(self.repo, self.returns())), 1)  # its night (12-11) is earlier anyway
        manifest = next((self.repo / R.MANIFEST_DIR).iterdir())
        lines = L.read_lines(manifest)
        lines[0]["night"] = "2026-12-31T00:00:00Z"  # even one with a later night: no settles_return
        manifest.write_text("".join(L.dumps(l) + "\n" for l in lines))
        self.assertEqual(len(R.unsettled_returns(self.repo, self.returns())), 1)

    def test_a_return_whose_old_key_is_still_scraped_stays_open_with_no_manifest_line(self):
        self.relabelled_then_back()
        self.scraped(NJ_D, NJ)
        dry = R.run(self.repo, self.scrape, now=day(2), relabel_again=True)
        self.assertEqual(([r["code"] for r in dry["returns_declined"]], dry["manifest_lines"]), (["old_key_still_scraped"], []))
        self.assertIn("return left open: S1379 " + NJ, R.summary(dry))
        self.assertIn("1 unsettled; 0 relabelled again, 0 kept, 1 left open", R.summary(dry))

    def test_two_open_returns_of_one_old_key_are_settled_by_one_relabel(self):
        # K -> N relabelled; K back (K, N); then N renamed on to M and relabelled; K back again, now (K, M).
        self.relabelled_then_back()
        M = NJ_D + "_2"
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        for l in lines:
            if L._dedupe_key(l["vote_event"]) == NJ_D:
                l["vote_event"]["dedupe_key"] = M
        path.write_text("".join(L.dumps(l) + "\n" for l in lines))
        (self.repo / R.MANIFEST_DIR / "2027-01-03-vote-keys-abcdef0.jsonl").write_text(json.dumps(
            {"path": self.PATH, "old_key": NJ_D, "new_key": M, "action": "relabelled", "night": "2026-12-22T10:00:00Z"}) + "\n")
        C = [{"option": "yes", "value": 22}, {"option": "no", "value": 9}]  # a later version, on both keys
        self.back([vote(M, counts=C), vote(NJ, counts=C)], "2026-12-24T10:00:00+00:00")
        self.publish()
        self.assertEqual([(r["old_key"], r["new_key"]) for r in self.returns()], [(NJ, NJ_D), (NJ, M)])
        self.scraped(M)
        for f in self.scrape.glob("vote_event_*.json"):
            if json.loads(f.read_text())["dedupe_key"] != M:
                f.unlink()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        got = {(l["new_key"], l["night"]): l for l in L.read_lines(self.repo / done["manifest"])}
        self.assertEqual(set(got), {(NJ_D, "2026-12-20T10:00:00Z"), (M, "2026-12-24T10:00:00Z")})
        self.assertTrue(all(l["settles_return"] is True and l["action"] == "relabelled" for l in got.values()))
        self.assertEqual(got[(NJ_D, "2026-12-20T10:00:00Z")]["relabelled_lines"], [])
        self.assertIn(f"{NJ_D} is {M} now", got[(NJ_D, "2026-12-20T10:00:00Z")]["note"])
        self.assertEqual(len(got[(M, "2026-12-24T10:00:00Z")]["relabelled_lines"]), 2)
        self.assertEqual({L._dedupe_key(l["vote_event"]) for l in self.log()}, {M})
        self.assertEqual(len(self.votes()), 1)
        self.assertEqual(R.unsettled_returns(self.repo, self.returns()), [])
        self.assertEqual(G.read_relabelled(self.repo / R.MANIFEST_DIR), {self.PATH: {NJ: M, NJ_D: M}})

    def test_a_return_logged_again_after_its_settle_is_settled_again(self):
        # A rebuild re-formats the old scrape after the settle: the return is logged again with after_settle, and
        # a second settle closes it with settles_after, the exact manifest name.
        self.relabelled_then_back()
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        git(self.repo, "push", "-q", "origin", "main")
        self.back([vote(NJ_D), vote(NJ)], "2026-12-20T10:00:00+00:00")
        self.publish()
        name = Path(first["manifest"]).name
        self.assertEqual([r.get("after_settle") for r in self.returns()], [None, name])
        self.assertEqual(len(self.votes()), 2)
        [open_] = R.unsettled_returns(self.repo, self.returns())
        self.assertEqual(open_["after_settle"], name)
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(3), relabel_again=True)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((line["settles_return"], line["settles_after"], line["night"]), (True, name, "2026-12-20T10:00:00Z"))
        self.assertEqual((R.unsettled_returns(self.repo, self.returns()), len(self.votes())), ([], 1))
        # A settling line without settles_after doesn't settle an after_settle return, nor the other way round.
        lines = [{k: v for k, v in line.items() if k != "settles_after"}]
        (self.repo / R.MANIFEST_DIR / Path(done["manifest"]).name).write_text("".join(L.dumps(l) + "\n" for l in lines))
        self.assertEqual([r.get("after_settle") for r in R.unsettled_returns(self.repo, self.returns())], [name])

    def test_a_kept_return_logged_again_is_kept_with_settles_after(self):
        self.relabelled_then_back()
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        git(self.repo, "push", "-q", "origin", "main")
        self.back([vote(NJ_D), vote(NJ)], "2026-12-20T10:00:00+00:00")
        self.publish()
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": NJ, "new_key": NJ_D}) + "\n")
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(3), keep=keep)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((line["action"], line["settles_after"]), ("kept", Path(first["manifest"]).name))
        self.assertEqual(R.unsettled_returns(self.repo, self.returns()), [])

    def test_a_return_of_another_vote_is_never_merged_and_stays_for_a_person(self):
        # Sartaj's S3612 case: the old key came back holding the roll call a person had kept apart.
        self.relabelled_then_back(counts=FIX)
        before = self.log()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"]), (["return_differs"], []))
        self.assertEqual(self.log(), before)
        self.assertIn("a person decides: --keep it if it's a roll call of its own", R.summary(done))
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": NJ, "new_key": NJ_D}) + "\n")
        kept = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), keep=keep)
        self.assertEqual([l["action"] for l in L.read_lines(self.repo / kept["manifest"])], ["kept"])
        self.assertEqual(R.unsettled_returns(self.repo, self.returns()), [])

    def test_a_return_is_left_open_when_the_new_key_changed_since(self):
        self.relabelled_then_back()  # identical on its night
        C = [{"option": "yes", "value": 22}, {"option": "no", "value": 9}]
        self.back([vote(NJ_D, counts=C)], "2026-12-22T10:00:00+00:00")  # the new key's vote is a new version now
        self.publish()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"]), (["new_key_changed_since"], []))

    def test_a_return_that_differed_on_its_night_is_left_open_even_if_it_matches_now(self):
        self.relabelled_then_back(counts=FIX)
        self.back([vote(NJ_D, counts=FIX)], "2026-12-22T10:00:00+00:00")
        self.publish()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"]), (["new_key_changed_since"], []))

    def test_a_keep_without_the_flag_leaves_the_other_returns_open(self):
        # Two returned keys in one bill, both real edits with the flag: keeping one needs no flag, the other waits.
        A, AD = "S1379_upper_Second_reading", "S1379_upper_Second_reading_2026-02-18"
        a = dict(start="2026-02-18T10:00:00+00:00", motion="Second")
        self.nights([vote(NJ), vote(A, **a)], [vote(NJ_D), vote(AD, **a)])
        self.publish()
        self.scraped(NJ_D, AD)
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(1))
        git(self.repo, "push", "-q", "origin", "main")
        self.back([vote(NJ_D), vote(NJ), vote(AD, **a), vote(A, **a)], "2026-12-20T10:00:00+00:00")
        self.publish()
        self.assertEqual(sorted(r["old_key"] for r in R.unsettled_returns(self.repo, self.returns())), sorted([NJ, A]))
        dry = R.run(self.repo, self.scrape, now=day(2), relabel_again=True)
        self.assertEqual(sorted(r["old_key"] for r in dry["settled_returns"]), sorted([NJ, A]))  # both would be edits
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": A, "new_key": AD}) + "\n")
        before = self.log()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), keep=keep)
        self.assertEqual([(l["action"], l["old_key"]) for l in L.read_lines(self.repo / done["manifest"])], [("kept", A)])
        self.assertEqual([(r["old_key"], r["code"]) for r in done["returns_declined"]], [(NJ, "waiting_relabel_again")])
        self.assertEqual(self.log(), before)
        self.assertEqual([r["old_key"] for r in R.unsettled_returns(self.repo, self.returns())], [NJ])

    def test_an_earlier_return_of_another_vote_isnt_hidden_by_a_later_identical_one(self):
        # K back holding another vote (differs, 12-20), then corrected to N's vote (identical, 12-22): only the latest
        # is the triple's open return, but the 12-20 line must never become an earlier version of N.
        self.relabelled_then_back(counts=FIX)
        self.back([vote(NJ_D), vote(NJ)], "2026-12-22T10:00:00+00:00")
        self.publish()
        self.assertEqual([r["vote"] for r in self.returns()], ["differs", "identical"])
        before = self.log()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"], self.log()),
                         (["return_differs"], [], before))

    def test_an_earlier_differs_return_keeps_the_key_open_even_when_every_line_is_a_version_now(self):
        # 12-20 K differs; 12-22 N takes that vote; 12-24 both a later one (identical). Every K line is a version of N
        # by now, but the 12-20 return differed on its night: a person decides.
        self.relabelled_then_back(counts=FIX)
        C = [{"option": "yes", "value": 22}, {"option": "no", "value": 9}]
        self.back([vote(NJ_D, counts=FIX)], "2026-12-22T10:00:00+00:00")
        self.back([vote(NJ_D, counts=C), vote(NJ, counts=C)], "2026-12-24T10:00:00+00:00")
        self.publish()
        self.assertEqual([r["vote"] for r in self.returns()], ["differs", "identical"])
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"]), (["new_key_changed_since"], []))

    def test_a_return_of_the_same_vote_after_the_new_key_was_corrected_is_left_open_and_not_for_keep(self):
        # N1: K back identical, then N gets a newer version: the same vote, but relabelling now is left to the follow-up.
        self.relabelled_then_back()
        C = [{"option": "yes", "value": 22}, {"option": "no", "value": 9}]
        self.back([vote(NJ_D, counts=C)], "2026-12-22T10:00:00+00:00")
        self.publish()
        before = self.log()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"], self.log()),
                         (["new_key_changed_since"], [], before))
        [line] = [l for l in R.summary(done).splitlines() if "return left open" in l]
        self.assertIn("don't --keep it", line)
        self.assertNotIn("roll call of its own", line)

    def test_a_rebuild_after_the_new_key_was_corrected_leaves_the_same_vote_open_as_new_key_changed_since(self):
        # Settled; then N corrected; then a rebuild re-formats the older scrape: K is logged again, "differs" against
        # the corrected N, though every K line is a version of N's vote.
        self.relabelled_then_back()
        first = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        self.assertEqual(len(first["settled_returns"]), 1)
        git(self.repo, "push", "-q", "origin", "main")
        C = [{"option": "yes", "value": 22}, {"option": "no", "value": 9}]
        self.back([vote(NJ_D, counts=C)], "2026-12-22T10:00:00+00:00")
        self.back([vote(NJ)], "2026-12-20T10:00:00+00:00")  # the rebuild: an older scrape, from before the key changed
        self.publish()
        [r] = R.unsettled_returns(self.repo, self.returns())
        self.assertEqual((r["vote"], r["after_settle"]), ("differs", Path(first["manifest"]).name))
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([x["code"] for x in done["returns_declined"]], done["manifest_lines"]), (["new_key_changed_since"], []))

    def test_a_line_under_the_old_key_that_is_no_version_of_the_new_keys_vote_isnt_merged(self):
        # Even with every return noted identical (a returns file from before a vote was corrected), a K line no N line
        # holds is another roll call's.
        self.relabelled_then_back(counts=FIX)
        self.back([vote(NJ_D), vote(NJ)], "2026-12-22T10:00:00+00:00")
        rets = [dict(r, vote="identical") for r in self.returns()]
        (self.repo / R.RETURNS).write_text("".join(json.dumps(r) + "\n" for r in rets))
        self.publish()
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        self.assertEqual(([r["code"] for r in done["returns_declined"]], done["manifest_lines"]), (["return_differs"], []))

    def test_a_keep_goes_on_while_a_renamed_key_waits_for_the_flag(self):
        # After the relabel the nightly notes a new rename in another bill; a person's --keep of a return needs no flag.
        self.relabelled_then_back()
        B, BD = "S1270_upper_Third", "S1270_upper_Third_2026-03-01"
        self.nights([dict(vote(B, start="2026-03-01T10:00:00+00:00"), bill_identifier="S1270")],
                    [dict(vote(BD, start="2026-03-01T10:00:00+00:00"), bill_identifier="S1270")], name="S1270")
        self.publish()
        self.scraped(NJ_D, BD)
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": NJ, "new_key": NJ_D}) + "\n")
        before = self.log()
        dry = R.run(self.repo, self.scrape, now=day(2), keep=keep)
        self.assertIn("1 renamed key(s) and 0 return(s) wait for --relabel-again: an --apply now commits today's manifest "
                      "without them, and a run with the flag then waits until 00:00 UTC", R.summary(dry))
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), keep=keep)
        self.assertNotIn("wait for --relabel-again: an --apply now", R.summary(done))  # committed: too late to say
        self.assertEqual([(l["action"], l["old_key"]) for l in L.read_lines(self.repo / done["manifest"])], [("kept", NJ)])
        self.assertEqual([(p["old_key"], p["code"]) for p in done["waiting"]], [(B, "waiting_relabel_again")])
        self.assertIn(f"renamed key waiting: S1270 {B} -> {BD}", R.summary(done))
        self.assertEqual(self.log(), before)
        git(self.repo, "push", "-q", "origin", "main")
        later = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(3), relabel_again=True)
        self.assertEqual([(l["action"], l["old_key"]) for l in L.read_lines(self.repo / later["manifest"])], [("relabelled", B)])

    def test_a_kept_return_drops_the_old_key_even_after_its_new_key_was_renamed_on(self):
        self.relabelled_then_back()
        M = NJ_D + "_2"
        (self.repo / R.MANIFEST_DIR / "2027-01-03-vote-keys-abcdef0.jsonl").write_text(json.dumps(
            {"path": self.PATH, "old_key": NJ_D, "new_key": M, "action": "relabelled", "night": "2026-12-22T10:00:00Z"}) + "\n")
        self.publish()
        keep = Path(self._tmp.name) / "keep.jsonl"
        keep.write_text(json.dumps({"path": self.PATH, "old_key": NJ, "new_key": NJ_D}) + "\n")
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), keep=keep)
        self.assertEqual(G.read_relabelled(self.repo / R.MANIFEST_DIR), {self.PATH: {NJ_D: M}})  # K is its own now

    def test_a_return_only_from_before_the_new_key_was_renamed_on_lists_its_edits(self):
        self.relabelled_then_back()
        M = NJ_D + "_2"
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        for l in lines:
            if L._dedupe_key(l["vote_event"]) == NJ_D:
                l["vote_event"]["dedupe_key"] = M
        path.write_text("".join(L.dumps(l) + "\n" for l in lines))
        (self.repo / R.MANIFEST_DIR / "2027-01-03-vote-keys-abcdef0.jsonl").write_text(json.dumps(
            {"path": self.PATH, "old_key": NJ_D, "new_key": M, "action": "relabelled", "night": "2026-12-22T10:00:00Z"}) + "\n")
        self.publish()
        for f in self.scrape.glob("vote_event_*.json"):
            f.unlink()
        self.scraped(M)
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(4), relabel_again=True)
        [line] = L.read_lines(self.repo / done["manifest"])
        self.assertEqual((line["new_key"], line["relabelled_lines"]), (NJ_D, [3]))
        self.assertIn(f"{NJ_D} is {M} now", line["note"])

    def test_a_dry_run_whose_return_key_is_renamed_tonight_leaves_the_return_open(self):
        self.relabelled_then_back()
        X = NJ_D + "_x"
        self.back([vote(X)], "2026-12-22T10:00:00+00:00")
        # The writer notes NJ -> X (NJ is back); here only N -> X is pending, so the plain pair is accepted.
        renames = L.read_lines(self.repo / R.RENAMES)
        [w] = [l for l in renames if (l["old_key"], l["new_key"]) == (NJ, X)]
        ids = sorted({l["id"] for l in self.log() if L._dedupe_key(l["vote_event"]) == NJ_D})
        renames = [l for l in renames if l is not w] + [{**w, "old_key": NJ_D, "old_ids": ids, "rule": "added_part"}]
        (self.repo / R.RENAMES).write_text("".join(json.dumps(l) + "\n" for l in renames))
        self.publish()
        dry = R.run(self.repo, None, relabel_again=True)  # no scrape: the plain pair is accepted, unconfirmed
        codes = [r["code"] for r in dry.get("returns_declined") or []]
        self.assertEqual(([p["old_key"] for p in dry["accepted"]], codes), ([NJ_D], ["new_key_relabelled_now"]))

    def test_a_torn_byte_in_the_returns_file_refuses_apply_cleanly(self):
        self.relabelled_then_back()
        with open(self.repo / R.RETURNS, "ab") as f:
            f.write(b'{"path": "\xc3"}\n')
        self.publish()
        lines, bad = R.read_returns(self.repo)
        self.assertEqual((len(lines), bad), (1, 1))
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        self.assertIn("vote_key_returns.jsonl don't read", str(e.exception))

    def test_a_return_relabelled_again_gets_the_new_key_as_logged(self):
        self.relabelled_then_back()
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        for l in lines:
            if l["vote_event"].get("dedupe_key") == NJ_D:
                l["vote_event"]["dedupe_key"] = NJ_D + " "  # a key logged with a space the reader strips
        path.write_text("".join(L.dumps(l) + "\n" for l in lines))
        self.publish()
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        self.assertEqual({l["vote_event"]["dedupe_key"] for l in L.read_lines(path)}, {NJ_D + " "})

    def test_a_returns_file_that_doesnt_read_refuses_apply(self):
        self.relabelled_then_back()
        with open(self.repo / R.RETURNS, "a") as f:
            f.write("{torn\n")
        self.publish()
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True, now=day(2), relabel_again=True)
        self.assertIn("vote_key_returns.jsonl don't read", str(e.exception))


class Files(Repo):
    """Every edit is checked before anything is written, and a log's other bytes stay as they are."""

    def test_a_line_that_doesnt_round_trip_is_declined_in_the_dry_run_and_nothing_is_half_written(self):
        for name in ("A1", "S1379"):
            k, kd = NJ.replace("S1379", name), NJ_D.replace("S1379", name)
            self.nights([dict(vote(k), bill_identifier=name)], [dict(vote(kd), bill_identifier=name)], name=name)
        path = self.bill("S1379") / L.VOTE_EVENT_LOG_FILE
        raw = path.read_text().splitlines()
        raw[0] = json.dumps(json.loads(raw[0]), separators=(",", ":"))  # as another serializer spaced it
        path.write_text("\n".join(raw) + "\n")
        self.publish()
        self.scraped(NJ_D, NJ_D.replace("S1379", "A1"))
        shaped = path.read_bytes()
        dry = R.run(self.repo, self.scrape)
        self.assertEqual([p["path"].rsplit("/", 1)[1] for p in dry["accepted"]], ["A1"])
        self.assertEqual([(p["path"].rsplit("/", 1)[1], p["code"]) for p in dry["declined"]], [("S1379", "no_round_trip")])
        done = R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertEqual((git(self.repo, "status", "--porcelain"), git(self.repo, "rev-list", "--count", "origin/main..HEAD")), ("", "1"))
        self.assertEqual(path.read_bytes(), shaped)
        self.assertEqual([(l["path"].rsplit("/", 1)[1], l["action"]) for l in L.read_lines(self.repo / done["manifest"])],
                         [("A1", "relabelled"), ("S1379", "declined")])

    def test_blank_lines_and_a_missing_last_newline_keep_their_bytes(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        path.write_bytes(b"\n" + path.read_bytes().replace(b"\n", b"\n\n", 1).rstrip(b"\n"))
        self.publish()
        self.scraped(NJ_D)
        shaped = path.read_bytes()
        R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        after = path.read_bytes()
        self.assertEqual((after.count(b"\n"), after[:1], after[-1:] != b"\n"), (shaped.count(b"\n"), b"\n", True))
        self.assertEqual(len(self.votes()), 1)


class CurrentScrape(Repo):
    def test_a_vote_file_that_doesnt_read_is_reported_and_apply_refuses(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        (self.scrape / "vote_event_broken.json").write_text('{"dedupe_key": "' + NJ)  # the old key, cut off
        dry = R.run(self.repo, self.scrape)
        self.assertIn("1 vote file(s) of the current scrape don't read", " ".join(dry["scrape_problems"]))
        self.assertIn("(--apply refuses)", R.summary(dry))
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("don't read", str(e.exception))
        self.assertEqual(git(self.repo, "rev-list", "--count", "origin/main..HEAD"), "0")

    def test_only_the_states_data_folder_is_read_not_below_it(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        checkout = Path(self._tmp.name) / "checkout"
        folder = checkout / "_data" / "nj"
        (folder / "old").mkdir(parents=True)
        (folder / "vote_event_0.json").write_text(json.dumps({"dedupe_key": NJ_D}))
        (folder / "old" / "vote_event_1.json").write_text(json.dumps({"dedupe_key": NJ}))
        self.assertEqual(R.scrape_keys_of(checkout, "nj"), ({NJ_D}, [], 1))
        self.assertEqual(len(R.run(self.repo, checkout)["accepted"]), 1)  # the old key below isn't "still scraped"

    def test_a_plain_folder_cant_be_matched_to_the_last_processed_scrape(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        (self.repo / ".windycivi" / "last-processed-sha").write_text("0" * 40 + "\n")
        self.publish()
        self.scraped(NJ_D)
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("plain folder", str(e.exception))


class CurrentScrapeMore(Repo):
    def test_a_plain_folder_on_a_repo_without_the_marker_warns_loudly(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)
        dry = R.run(self.repo, self.scrape)
        self.assertEqual(dry["scrape_warnings"], [R.PLAIN_NO_MARKER])
        self.assertIn("WARNING: --scrape is a plain folder", R.summary(dry))

    def test_a_scrape_with_no_vote_files_is_refused(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        dry = R.run(self.repo, self.scrape)
        self.assertIn("the current scrape has no vote files", " ".join(dry["scrape_problems"]))
        with self.assertRaises(SystemExit):
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)

    def test_a_scraper_checkout_is_read_from_its_commit(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        scraper, origin = Path(self._tmp.name) / "scraper", Path(self._tmp.name) / "scraper.git"
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(origin)], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", str(scraper)], check=True)
        git(scraper, "config", "user.name", "test")
        git(scraper, "config", "user.email", "test@example.invalid")
        (scraper / "_data" / "nj").mkdir(parents=True)
        (scraper / "_data" / "nj" / "vote_event_0.json").write_text(json.dumps(vote(NJ_D)))
        git(scraper, "add", "-A")
        git(scraper, "commit", "-q", "-m", "scrape")
        git(scraper, "remote", "add", "origin", str(origin))
        git(scraper, "push", "-q", "origin", "main")
        (self.repo / ".windycivi" / "last-processed-sha").write_text(git(scraper, "rev-parse", "HEAD") + "\n")
        self.publish()
        (scraper / "_data" / "nj" / "vote_event_0.json").unlink()  # a local edit (or no checkout): not the scrape
        (scraper / "_data" / "nj" / "vote_event_1.json").write_text(json.dumps(vote(NJ)))
        dry = R.run(self.repo, scraper)
        self.assertEqual((dry["scrape_problems"], len(dry["accepted"])), ([], 1))
        self.assertIn(git(scraper, "rev-parse", "HEAD")[:12], dry["scrape"])
        self.assertEqual(len(R.run(self.repo, scraper, apply=True, auditor_ready=True)["accepted"]), 1)


class RenamesFile(Repo):
    def test_a_line_that_doesnt_read_is_counted_and_apply_refuses(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        with open(self.repo / R.RENAMES, "a", encoding="utf-8") as f:
            f.write('{"path": "cut off\n')
        self.publish()
        self.scraped(NJ_D)
        dry = R.run(self.repo, self.scrape)
        self.assertEqual((dry["renames_unreadable"], len(dry["accepted"])), (1, 1))
        self.assertIn("1 line(s) don't read (--apply refuses)", R.summary(dry))
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("don't read", str(e.exception))

    def test_a_torn_byte_in_the_renames_file_is_a_line_that_doesnt_read(self):
        (self.repo / R.RENAMES).parent.mkdir(parents=True)
        good = json.dumps({"path": S1379, "old_key": NJ, "new_key": NJ_D}).encode()
        (self.repo / R.RENAMES).write_bytes(good + b"\n" + b'{"path": "\xff\xfe"}\n' + good + b"\n")
        lines, bad = R.read_renames(self.repo)
        self.assertEqual((len(lines), bad), (2, 1))

    def test_a_key_holding_a_line_separator_reads_as_one_line(self):
        key = NJ + "\u2028x\x85y"
        (self.repo / R.RENAMES).parent.mkdir(parents=True)
        (self.repo / R.RENAMES).write_text(json.dumps({"path": S1379, "old_key": key, "new_key": NJ_D}, ensure_ascii=False) + "\n",
                                           encoding="utf-8")
        lines, bad = R.read_renames(self.repo)
        self.assertEqual((len(lines), bad, lines[0]["old_key"]), (1, 0, key))


class Extras(Repo):
    NC_OLD, NC_NEW = "[S]-401", "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/S/401"

    def test_nc_s_roll_call_number_is_listed_only_with_show_extra_and_never_applied(self):
        self.nights([vote(self.NC_OLD, start="2025-06-25T02:38:00-04:00")], [vote(self.NC_NEW, start="2025-06-25T14:38:00-04:00")])
        self.publish()
        self.scraped(self.NC_NEW)
        self.assertEqual(R.run(self.repo, self.scrape), {**R.run(self.repo, self.scrape), "accepted": [], "declined": []})
        shown = R.run(self.repo, self.scrape, extra=True)
        self.assertEqual([(p["rule"], p["reason"]) for p in shown["declined"]],
                         [("nc_roll_call_number", "an opt-in rule: not relabelled unless --rules enables it")])
        with self.assertRaises(SystemExit):
            R.run(self.repo, self.scrape, extra=True, apply=True, auditor_ready=True)

    def test_nc_without_the_12_hour_shift_is_no_pair(self):
        # The writer already matches it by its fallback: one vote under one id.
        self.nights([vote(self.NC_OLD)], [vote(self.NC_NEW)])
        self.assertEqual(len({l["id"] for l in self.log()}), 1)
        self.assertEqual(R.run(self.repo, None, extra=True)["declined"], [])

    def test_a_motion_classification_only_change_is_listed_with_show_extra(self):
        self.nights([vote(PR, classification=["passage"])], [vote(PR + "-0003")])
        self.scraped(PR + "-0003")
        self.assertEqual(R.run(self.repo, self.scrape)["declined"], [])
        shown = R.run(self.repo, self.scrape, extra=True)
        self.assertEqual([(p["rule"], p["vote"]) for p in shown["declined"]], [("motion_classification_only", "differs")])


class Seed(Repo):
    """Repos doubled before the nightly kept a renames file: the rename night is replayed from its own scrape."""

    def setUp(self):
        super().setUp()
        self.scraper = Path(self._tmp.name) / "scraper"
        subprocess.run(["git", "init", "-q", "-b", "main", str(self.scraper)], check=True)
        origin = Path(self._tmp.name) / "scraper-origin.git"
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(origin)], check=True)
        git(self.scraper, "remote", "add", "origin", str(origin))
        git(self.scraper, "config", "user.name", "test")
        git(self.scraper, "config", "user.email", "test@example.invalid")

    def scrape_night(self, votes, when, read_in=None, id_rule=None):
        """One scrape: the scraper's commit at `when`, then main's nightly (findings off) with first_seen = its %cI,
        reading the files in `read_in` order (file numbers; default: by name), with the writer's id rule `id_rule`
        (default: today's)."""
        folder = self.scraper / "_data" / "nj"
        folder.mkdir(parents=True, exist_ok=True)
        for f in folder.glob("*.json"):
            f.unlink()
        for n, v in enumerate(votes):
            (folder / f"vote_event_{n:03d}.json").write_text(json.dumps(v), encoding="utf-8")
        git(self.scraper, "add", "-A")
        subprocess.run(["git", "-C", str(self.scraper), "commit", "-q", "--allow-empty", "-m", "scrape"], check=True,
                       env={**os.environ, "GIT_COMMITTER_DATE": when, "GIT_AUTHOR_DATE": when})
        git(self.scraper, "push", "-q", "origin", "main")
        seen = git(self.scraper, "log", "-1", "--format=%cI")
        order = [votes[n] for n in read_in] if read_in else votes
        with R._id_rule(id_rule or L._unique_id):
            L.append_votes(self.bill(), [L.vote_event_line(v, seen) for v in order], "nj")  # main: no findings
        (self.repo / ".windycivi").mkdir(exist_ok=True)  # what action.yml records after each run
        (self.repo / ".windycivi" / "last-processed-sha").write_text(
            git(self.scraper, "log", "-1", "--format=%H", "--", "_data/nj/") + "\n")
        return seen

    def test_a_rename_night_is_seeded_and_relabelled_in_one_commit(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-17T00:43:28+00:00")
        self.publish()
        self.assertEqual(self.renames(), [])  # main kept no renames file
        dry = R.run(self.repo, None, seed_from=self.scraper)
        [n] = dry["seed"]["nights"]
        self.assertEqual((n["night"], n["differences"], n["lines_reproduced"], dry["seed"]["stopped"]), ("2026-12-16T00:43:28Z", [], 1, None))
        self.assertEqual([(p["old_key"], p["new_key"], p["source"]) for p in dry["accepted"]], [(NJ, NJ_D, "seed")])
        self.assertEqual(dry["log_only_not_noted"], [])
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")  # a dry run writes nothing
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        self.assertEqual(git(self.repo, "rev-list", "--count", "origin/main..HEAD"), "1")
        changed = sorted(git(self.repo, "diff", "--name-only", "HEAD~1", "HEAD").splitlines())
        self.assertEqual(changed, sorted([done["manifest"], str(R.RENAMES), str((self.bill() / L.VOTE_EVENT_LOG_FILE).relative_to(self.repo))]))
        [line] = self.renames()
        sha = git(self.scraper, "rev-list", "-n1", "--before=2026-12-16T00:43:29+00:00", "main")
        self.assertEqual((line["source"], line["scrape_commit"], line["night"], line["old_key"], line["new_key"]), ("seed", sha, "2026-12-16T00:43:28Z", NJ, NJ_D))
        self.assertEqual(len(self.votes()), 1)
        # Nothing is left: the pair is in a manifest, the seed finds only what the file already holds.
        again = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual((again["accepted"], again["pending"], again["seed"]["new_pairs"]), ([], 0, 0))

    def test_a_night_logged_by_the_writer_before_685_is_reproduced_by_its_id_rule(self):
        # NJ's A1662 shape: another vote of the day holds the plain id, so the old key K got plain~h. On the
        # rename night the writer before #685 gave K's dated key plain~h again: the same id as K's line. Today's
        # writer gives it a free id, so only the old rule reproduces the logged bytes.
        old, other = R._unique_id_before_685, "S1379_upper_Second_reading"
        self.scrape_night([vote(other, motion="Second reading"), vote(NJ)], "2026-12-10T10:00:00+00:00", id_rule=old)
        self.scrape_night([vote(other, motion="Second reading"), vote(NJ_D)], "2026-12-16T00:43:28+00:00", id_rule=old)
        self.publish()
        ids = [l["id"] for l in self.log()]
        self.assertEqual((len(ids), ids[2] == ids[1], ids[0] == ids[1]), (3, True, False))  # the shared id
        with R._id_rule(L._unique_id):  # what today's writer would have logged instead: another id
            today = L.select_new_votes(self.log()[:2], set(ids[:2]), [
                L.vote_event_line(vote(other, motion="Second reading"), "2026-12-16T00:43:28+00:00"),
                L.vote_event_line(vote(NJ_D), "2026-12-16T00:43:28+00:00")])
        self.assertNotEqual(today[0]["id"], ids[2])
        dry = R.run(self.repo, None, seed_from=self.scraper)
        [n] = dry["seed"]["nights"]
        self.assertEqual((n["differences"], n["lines_reproduced"], n["bills_by_id_rule"], dry["seed"]["stopped"]),
                         ([], 1, {"before_685": 1}, None))
        self.assertEqual([(p["old_key"], p["new_key"]) for p in dry["seed"]["pairs"]], [(NJ, NJ_D)])
        self.assertIn("by the writer's id rule: before_685 1", R.summary(dry))
        self.assertIs(L._unique_id, R.ID_RULES[0][1])  # the replay put the writer's rule back

    def test_a_night_no_id_rule_reproduces_stops_the_seed(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        lines[1]["id"] = "an id no rule makes"
        path.write_text("".join(L.dumps(l) + "\n" for l in lines), encoding="utf-8")
        self.publish()
        dry = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual((len(dry["seed"]["nights"][0]["differences"]), dry["seed"]["nights"][0]["bills_by_id_rule"]), (1, {}))
        self.assertIsNotNone(dry["seed"]["stopped"])

    def test_a_seed_that_finds_no_night_warns_unless_a_night_is_named(self):
        nc_old, nc_new = "[S]-401", "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/S/401"
        self.scrape_night([vote(nc_old, start="2025-06-25T02:38:00-04:00")], "2026-11-20T10:00:00+00:00")
        night = self.scrape_night([vote(nc_new, start="2025-06-25T14:38:00-04:00")], "2026-11-28T16:32:02+00:00")
        self.publish()
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            dry = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual(dry["seed"]["nights"], [])
        self.assertIn("--night 2026-11-28T16:32:02Z", dry["seed_warning"])
        self.assertIn("WARNING: --seed-from", err.getvalue())
        self.assertIn("WARNING: seed:", R.summary(dry))
        named = R.run(self.repo, None, seed_from=self.scraper, nights=[night])
        self.assertNotIn("seed_warning", named)
        self.assertEqual([p["rule"] for p in named["seed"]["pairs"]], ["nc_roll_call_number"])

    def test_a_scrape_the_data_repo_hasnt_processed_or_a_clone_behind_its_origin_is_refused(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.publish()
        (self.scraper / "_data" / "nj" / "vote_event_009.json").write_text(json.dumps(vote(NJ_D + "_x")))
        git(self.scraper, "add", "-A")
        git(self.scraper, "commit", "-q", "-m", "a scrape no nightly has processed yet")
        git(self.scraper, "push", "-q", "origin", "main")
        dry = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual(len(dry["scrape_problems"]), 1)
        self.assertIn("a nightly is due, or the clone is stale", dry["scrape_problems"][0])
        with self.assertRaises(SystemExit):
            R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        git(self.scraper, "reset", "-q", "--hard", "HEAD~1")  # the processed scrape, but its origin has a newer one
        dry = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual(dry["scrape_problems"], ["the scraper clone isn't its origin's newest commit: clone it again"])
        with self.assertRaises(SystemExit):
            R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        self.assertEqual(git(self.repo, "rev-list", "--count", "origin/main..HEAD"), "0")

    def test_a_decision_is_applied_with_its_nights_seed_not_before_it(self):
        # Deciding without the seed is refused (its night isn't seeded); with the seed in the same run, the night's
        # pairs are noted and the decision applies.
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.publish()
        path = Path(self._tmp.name) / "decisions.jsonl"
        path.write_text(json.dumps({"path": "/".join(self.bill().relative_to(self.repo).parts), "old_key": NJ,
                                    "relabel_to": NJ_D, "reason": "one_roll_call"}) + "\n", encoding="utf-8")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scraper, apply=True, auditor_ready=True, decide=path)
        self.assertIn("the log alone finds", str(e.exception))
        self.assertEqual(git(self.repo, "status", "--porcelain"), "")
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, decide=path)
        self.assertEqual([(l["action"], l.get("decided_by")) for l in L.read_lines(self.repo / done["manifest"])], [("relabelled", "person")])
        self.assertEqual([l["source"] for l in self.renames()], ["seed"])
        self.assertEqual(len(self.votes()), 1)

    def _two_renames_one_noted(self):
        """12-12: A renamed to A_D before #684 (the log alone finds it); 12-16: NJ to NJ_D, which the nightly noted."""
        A = "S1379_upper_Second_reading_SLA"
        self.scrape_night([vote(NJ), vote(A, motion="Second reading")], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ), vote(A + "_2026-02-17", motion="Second reading")], "2026-12-12T10:00:00+00:00")
        self.scrape_night([vote(NJ_D), vote(A + "_2026-02-17", motion="Second reading")], "2026-12-16T00:43:28+00:00")
        (self.repo / R.RENAMES).write_text(json.dumps({"path": S1379, "old_key": NJ, "new_key": NJ_D, "new_keys": [NJ_D],
            "rule": "added_day", "vote": "identical", "night": "2026-12-16T00:43:28Z",
            "old_ids": sorted({l["id"] for l in self.log() if l["vote_event"]["dedupe_key"] == NJ})}) + "\n")
        self.publish()

    def test_a_plain_apply_waits_for_a_night_only_the_log_finds(self):
        # #688's plain --apply --scrape relabelled the noted pair and locked the 12-12 night out of the seed.
        self._two_renames_one_noted()
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scraper, apply=True, auditor_ready=True, now=day(1))
        self.assertIn("on night(s) 2026-12-12T10:00:00Z", str(e.exception))
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, now=day(1))
        self.assertEqual(sorted(p["old_key"] for p in done["accepted"]), sorted([NJ, "S1379_upper_Second_reading_SLA"]))
        self.assertEqual(len(self.votes()), 2)

    def test_a_decision_with_a_pending_pair_waits_for_an_earlier_night_only_the_log_finds(self):
        self._two_renames_one_noted()
        path = Path(self._tmp.name) / "decisions.jsonl"
        path.write_text(json.dumps({"path": S1379, "old_key": NJ, "relabel_to": NJ_D, "reason": "one_roll_call"}) + "\n")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scraper, apply=True, auditor_ready=True, decide=path, now=day(1))
        self.assertIn("on night(s) 2026-12-12T10:00:00Z", str(e.exception))
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, decide=path, now=day(1))
        self.assertEqual((len(done["decided"]), len(done["accepted"]), len(self.votes())), (1, 1, 2))

    def test_a_decision_no_rule_pairs_isnt_refused_for_good(self):
        # A person's K -> D that no rule finds: the log alone finds nothing, so nothing waits on a seed.
        K, D = "S1379_upper_Old_motion", "S1379_upper_New_motion"
        self.scrape_night([vote(K, motion="Old motion")], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(D, motion="New motion")], "2026-12-16T00:43:28+00:00")
        self.publish()
        path = Path(self._tmp.name) / "decisions.jsonl"
        path.write_text(json.dumps({"path": S1379, "old_key": K, "relabel_to": D, "reason": "one_roll_call"}) + "\n")
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, decide=path)
        self.assertEqual((len(done["decided"]), len(self.votes())), (1, 1))

    def test_a_night_already_relabelled_is_named_not_replayed(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.publish()
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        git(self.repo, "push", "-q", "origin", "main")
        again = R.run(self.repo, None, seed_from=self.scraper, nights=["2026-12-16T00:43:28+00:00"])
        self.assertEqual((again["seed"]["stopped"], again["seed"]["nights"]), (None, []))
        self.assertEqual(again["already_relabelled"], [{"night": "2026-12-16T00:43:28+00:00", "manifest": Path(done["manifest"]).name}])
        self.assertIn("2026-12-16T00:43:28+00:00 is already relabelled (manifest ", R.summary(again))

    def test_when_every_seeded_pair_is_declined_apply_still_records_them(self):
        self.scrape_night([vote(NJ, rows=X)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D, rows=X), vote(NJ_D + "_2", rows=X)], "2026-12-16T00:43:28+00:00")
        self.publish()
        done = R.run(self.repo, None, apply=True, seed_from=self.scraper, auditor_ready=True)
        self.assertEqual((done["accepted"], git(self.repo, "rev-list", "--count", "origin/main..HEAD")), ([], "1"))
        self.assertEqual([(l["action"], l["reason"]) for l in L.read_lines(self.repo / done["manifest"])], [("declined", "ambiguous")] * 2)
        self.assertEqual([e["source"] for e in self.renames()], ["seed", "seed"])  # the seeded lines are saved

    def test_each_manifest_line_names_the_scrape_it_was_checked_against(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.publish()
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        [line] = L.read_lines(self.repo / done["manifest"])
        head = git(self.scraper, "rev-parse", "HEAD")
        self.assertEqual((line["scrape_head"], line["last_processed_sha"]), (head, head))

    def test_opt_in_pairs_are_written_but_relabelled_only_when_their_rule_is_enabled(self):
        nc_old, nc_new = Extras.NC_OLD, Extras.NC_NEW
        self.scrape_night([vote(nc_old, start="2025-06-25T02:38:00-04:00")], "2026-11-20T10:00:00+00:00")
        self.scrape_night([vote(nc_new, start="2025-06-25T14:38:00-04:00")], "2026-11-28T16:32:02+00:00")
        self.publish()
        night = ["2026-11-28T16:32:02Z"]  # the log-only replay finds only the applied rules' nights
        done = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, nights=night)
        [line] = self.renames()
        self.assertEqual({k: line[k] for k in ("rule", "vote", "night", "source")},
                         {"rule": "nc_roll_call_number", "vote": "differs", "night": "2026-11-28T16:32:02Z", "source": "seed"})  # the clock fix
        self.assertEqual((done["accepted"], done["manifest"], [p["code"] for p in done["declined"]]), ([], None, ["extra_rule"]))
        self.assertEqual(len(self.votes()), 2)  # not relabelled
        self.assertIn("none relabelled", git(self.repo, "log", "-1", "--format=%s"))
        git(self.repo, "push", "-q", "origin", "main")
        with self.assertRaises(SystemExit):
            R.run(self.repo, None, seed_from=self.scraper, rules=("no_such_rule",))
        enabled = R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper, rules=("nc_roll_call_number",))
        self.assertEqual([(l["rule"], l["action"]) for l in L.read_lines(self.repo / enabled["manifest"])],
                         [("nc_roll_call_number", "relabelled")])
        self.assertEqual(len(self.votes()), 1)

    def test_a_bill_read_in_another_file_order_is_still_reproduced(self):
        # The runner reads files in its disk's hash order. Two new votes of one day and chamber: the one read
        # first gets the plain id, the other "~hash". Another order that gives the logged bytes is that night's.
        a = vote("S1379_upper_A", motion="Motion A", start="2026-03-01T10:00:00+00:00")
        b = vote("S1379_upper_B", motion="Motion B", rows=Y, start="2026-03-01T10:00:00+00:00")
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D), a, b], "2026-12-16T00:43:28+00:00", read_in=[2, 0, 1])
        self.publish()
        report = R.run(self.repo, None, seed_from=self.scraper)
        [n] = report["seed"]["nights"]
        self.assertEqual((n["differences"], n["bills_in_another_file_order"], n["lines_reproduced"]), ([], 1, 3))
        self.assertEqual([(p["old_key"], p["new_key"]) for p in report["accepted"]], [(NJ, NJ_D)])

    def test_a_replay_that_doesnt_reproduce_the_log_stops_the_seed(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        path = self.bill() / L.VOTE_EVENT_LOG_FILE
        lines = L.read_lines(path)
        lines[1]["chamber"] = "lower"  # not what the writer wrote that night
        path.write_text("".join(L.dumps(l) + "\n" for l in lines))
        self.publish()
        report = R.run(self.repo, None, seed_from=self.scraper)
        self.assertIn("doesn't reproduce the log in 1 bill(s)", report["seed"]["stopped"])
        self.assertEqual((report["accepted"], report["seed"]["pairs"]), ([], []))
        self.assertEqual(report["seed"]["nights"][0]["differences"][0]["path"], "country:us/state:nj/sessions/222/bills/S1379")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, None, apply=True, auditor_ready=True, seed_from=self.scraper)
        self.assertIn("the seed stopped", str(e.exception))

    def test_a_night_with_no_single_scraper_commit_stops_the_seed(self):
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        report = R.run(self.repo, None, seed_from=self.scraper, nights=["2026-12-15T00:00:00Z"])
        self.assertEqual(report["seed"]["stopped"], "no scraper commit at 2026-12-15T00:00:00Z")
        # Two commits at one time: which one the nightly read can't be told.
        (self.scraper / "_data" / "nj" / "vote_event_999.json").write_text(json.dumps(vote("S1379_upper_OTHER")))
        git(self.scraper, "add", "-A")
        subprocess.run(["git", "-C", str(self.scraper), "commit", "-q", "-m", "again"], check=True,
                       env={**os.environ, "GIT_COMMITTER_DATE": "2026-12-16T00:43:28+00:00"})
        report = R.run(self.repo, None, seed_from=self.scraper)
        self.assertIn("2 scraper commits at", report["seed"]["stopped"])

    def test_a_pair_the_log_alone_finds_but_the_scrape_refutes_is_reported(self):
        # The old key was still scraped, unchanged, beside an identical dated key: two roll calls. The log holds
        # only what changed, so a replay of it alone takes them for a rename; the seed sees the whole scrape,
        # notes nothing, and the cross-check lists the log-only pair.
        self.scrape_night([vote(NJ)], "2026-12-10T10:00:00+00:00")
        self.scrape_night([vote(NJ), vote(NJ_D)], "2026-12-16T00:43:28+00:00")
        self.publish()
        self.assertEqual([l["vote_event"]["dedupe_key"] for l in self.log()], [NJ, NJ_D])
        report = R.run(self.repo, None, seed_from=self.scraper)
        self.assertEqual((report["seed"]["stopped"], report["seed"]["pairs"], report["accepted"]), (None, [], []))
        self.assertEqual([(p["old_key"], p["new_key"]) for p in report["log_only_not_noted"]], [(NJ, NJ_D)])
        self.assertIn("found by the log-only replay but not noted (cross-check): 1", R.summary(report))


class Refusals(Repo):
    def setUp(self):
        super().setUp()
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.publish()
        self.scraped(NJ_D)

    def test_without_a_scrape(self):
        report = R.run(self.repo, None)
        self.assertIn("unconfirmed", report["accepted"][0])
        with self.assertRaises(SystemExit):
            R.run(self.repo, None, apply=True, auditor_ready=True)

    def test_a_dirty_checkout(self):
        (self.repo / "note.txt").write_text("x")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("uncommitted", str(e.exception))

    def test_a_checkout_behind_origin(self):
        # A nightly landed after the checkout was made.
        other = Path(self._tmp.name) / "other"
        subprocess.run(["git", "clone", "-q", str(self.origin), str(other)], check=True)
        (other / "x.txt").write_text("x")
        git(other, "add", "x.txt")
        git(other, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-q", "-m", "nightly")
        git(other, "push", "-q", "origin", "main")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("isn't origin's main", str(e.exception))
        self.assertEqual(len(self.votes()), 2)

    def test_a_checkout_not_on_main(self):
        git(self.repo, "checkout", "-q", "-b", "other")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True, auditor_ready=True)
        self.assertIn("isn't on main", str(e.exception))


if __name__ == "__main__":
    unittest.main()
