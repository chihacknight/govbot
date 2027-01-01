"""Tests for relabel_vote_keys.py: the one-time relabel of renamed vote keys."""
import contextlib
import io
import json
import os
import re
import subprocess
import tempfile
import unittest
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
        done = R.run(self.repo, self.scrape, apply=True)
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
        done = R.run(self.repo, self.scrape, apply=True)
        self.assertEqual([(p["rule"], p["vote"]) for p in done["accepted"]], [("added_day", "differs")])
        [shown] = self.votes()
        self.assertEqual(shown["counts"], FIX)

    def test_an_added_part_rename_is_relabelled(self):
        self.nights([vote(PR)], [vote(PR + "-0003")])
        self.publish()
        self.scraped(PR + "-0003")
        done = R.run(self.repo, self.scrape, apply=True)
        self.assertEqual([(p["rule"], p["vote"]) for p in done["accepted"]], [("added_part", "identical")])
        self.assertEqual(len(self.votes()), 1)

    def test_other_lines_and_bills_keep_their_bytes(self):
        self.nights([vote(NJ)], [vote(NJ_D)])
        self.nights([vote("A1_upper_3RDG")], name="A1")
        self.nights([vote("S2_upper_3RDG"), vote("S2_upper_CONCUR", motion="Concur")], name="S2")
        self.publish()
        self.scraped(NJ_D, "A1_upper_3RDG", "S2_upper_3RDG", "S2_upper_CONCUR")
        before = {p: p.read_bytes() for p in R.bill_logs(self.repo)}
        done = R.run(self.repo, self.scrape, apply=True)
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
        done = R.run(self.repo, self.scrape, apply=True)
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
        self.assertEqual([d["reason"] for d in R.check(Path("x"), lines, pairs, None)[1]], ["the old id also holds another key"])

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
        self.assertEqual(self.reasons(report), ["ambiguous: two or more new keys could be the old vote; a person decides"] * 2)
        self.assertEqual(report["votes_after"], report["votes_before"])

    def test_the_new_line_is_found_by_key_and_night_not_new_id(self):
        # new_id is only a hint (it can be an old id): the pair's night must be the new key's first line's, as times.
        lines = [{"id": "a", "vote_event": vote(NJ), "first_seen": "2026-12-10T10:00:00+00:00"},
                 {"id": "a", "vote_event": vote(NJ_D), "first_seen": "2026-12-11T10:00:00Z"}]
        pair = {"old_key": NJ, "new_key": NJ_D, "rule": "added_day", "vote": "identical", "extra": False, "new_id": "a"}
        self.assertEqual(R.check(Path("x"), lines, [{**pair, "night": "2026-12-11T10:00:00+00:00"}], None)[1], [])
        self.assertEqual([d["reason"] for d in R.check(Path("x"), lines, [{**pair, "night": "2026-12-12T10:00:00Z"}], None)[1]],
                         ["the new key's first line isn't of the noted night"])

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
        done = R.run(self.repo, self.scrape, apply=True)
        name = Path(done["manifest"]).name
        self.assertRegex(name, self.AUDITOR)
        self.assertEqual(name, f"{datetime.now(timezone.utc).date().isoformat()}-vote-keys-{head[:7]}.jsonl")
        # 21:00 in Chicago on 01-01 is 01-02 in UTC.
        chicago = datetime(2027, 1, 1, 21, 0, tzinfo=timezone(timedelta(hours=-6)))
        self.assertEqual(R.manifest_name("0123456789abcdef", chicago), "2027-01-02-vote-keys-0123456.jsonl")
        # Its triples are no longer pending; a manifest of another name is not read.
        self.assertEqual(R.pending(self.repo), {})
        (self.repo / R.MANIFEST_DIR / "notes.jsonl").write_text("")
        self.assertEqual(R.pending(self.repo), {})


class Extras(Repo):
    NC_OLD, NC_NEW = "[S]-401", "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/S/401"

    def test_nc_s_roll_call_number_is_listed_only_with_show_extra_and_never_applied(self):
        self.nights([vote(self.NC_OLD, start="2025-06-25T02:38:00-04:00")], [vote(self.NC_NEW, start="2025-06-25T14:38:00-04:00")])
        self.publish()
        self.scraped(self.NC_NEW)
        self.assertEqual(R.run(self.repo, self.scrape), {**R.run(self.repo, self.scrape), "accepted": [], "declined": []})
        shown = R.run(self.repo, self.scrape, extra=True)
        self.assertEqual([(p["rule"], p["reason"]) for p in shown["declined"]],
                         [("nc_roll_call_number", "extra rule: listed only, not applied in this version")])
        with self.assertRaises(SystemExit):
            R.run(self.repo, self.scrape, extra=True, apply=True)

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
        git(self.scraper, "config", "user.name", "test")
        git(self.scraper, "config", "user.email", "test@example.invalid")

    def scrape_night(self, votes, when, read_in=None):
        """One scrape: the scraper's commit at `when`, then main's nightly (findings off) with first_seen = its %cI,
        reading the files in `read_in` order (file numbers; default: by name)."""
        folder = self.scraper / "_data" / "nj"
        folder.mkdir(parents=True, exist_ok=True)
        for f in folder.glob("*.json"):
            f.unlink()
        for n, v in enumerate(votes):
            (folder / f"vote_event_{n:03d}.json").write_text(json.dumps(v), encoding="utf-8")
        git(self.scraper, "add", "-A")
        subprocess.run(["git", "-C", str(self.scraper), "commit", "-q", "--allow-empty", "-m", "scrape"], check=True,
                       env={**os.environ, "GIT_COMMITTER_DATE": when, "GIT_AUTHOR_DATE": when})
        seen = git(self.scraper, "log", "-1", "--format=%cI")
        order = [votes[n] for n in read_in] if read_in else votes
        L.append_votes(self.bill(), [L.vote_event_line(v, seen) for v in order], "nj")  # main: no findings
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
        done = R.run(self.repo, None, apply=True, seed_from=self.scraper)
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
            R.run(self.repo, None, apply=True, seed_from=self.scraper)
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
            R.run(self.repo, None, apply=True)

    def test_a_dirty_checkout(self):
        (self.repo / "note.txt").write_text("x")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True)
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
            R.run(self.repo, self.scrape, apply=True)
        self.assertIn("isn't origin's main", str(e.exception))
        self.assertEqual(len(self.votes()), 2)

    def test_a_checkout_not_on_main(self):
        git(self.repo, "checkout", "-q", "-b", "other")
        with self.assertRaises(SystemExit) as e:
            R.run(self.repo, self.scrape, apply=True)
        self.assertIn("isn't on main", str(e.exception))


if __name__ == "__main__":
    unittest.main()
