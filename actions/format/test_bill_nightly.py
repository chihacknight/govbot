#!/usr/bin/env python3
"""Offline tests for the nightly bill update: every bill processed every night,
new actions decided against the log, and the three guards (utils/bill_guards.py).

    cd actions/format && python3 test_bill_nightly.py

Each test runs whole nights through load_json_files + process_and_save, the
path main.py takes.
"""

import contextlib
import io
import json
import os
import re
import sys
import tempfile
import unittest
from unittest import mock
from datetime import datetime, timedelta, timezone
from pathlib import Path

from handlers import bill as H
from postprocessors.cleanup_placeholders import cleanup_placeholders
from utils.set_aside import SET_ASIDE_FILE, session_starts
from utils import bill_guards as G
from utils import log_jsonl as L
from utils import set_aside as A
from utils.io_utils import load_json_files
from utils.process_utils import process_and_save
from utils.timestamp_tracker import read_latest_timestamps

UPPER = '~{"classification": "upper"}'
LOWER = '~{"classification": "lower"}'
NIGHTS = [f"2026-12-0{n}T10:00:00+00:00" for n in range(1, 10)]


def action(desc, date="2026-01-14", org=UPPER, cls=None):
    return {"description": desc, "date": date, "organization_id": org, "classification": cls or []}


def bill(identifier="HB69", actions=None, **fields):
    data = {
        "legislative_session": "2026",
        "identifier": identifier,
        "title": f"A bill {identifier}",
        "actions": actions if actions is not None else [action("Introduced", cls=["introduction"])],
        "sponsorships": [{"name": "Rep. A", "primary": True}],
        "versions": [{"note": "Introduced", "links": [{"url": f"https://x/{identifier}/1.pdf"}]}],
        "sources": [{"url": f"https://x/{identifier}"}],
    }
    data.update(fields)
    return data


class Nights(unittest.TestCase):
    # The scrape's jurisdiction file, as a dict (None: the scrape has none).
    jurisdiction = None

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.repo = self.root / "repo"
        self.errors = self.repo / ".windycivi" / "errors"
        self.errors.mkdir(parents=True)
        self.night_no = 0

    def tearDown(self):
        self._tmp.cleanup()

    def night(self, *bills, votes=()):
        """One night's scrape: write the bill (and vote) files, run the formatter on them. A str
        bill is written as is (a file that isn't JSON)."""
        first_seen = NIGHTS[self.night_no]
        self.night_no += 1
        scrape = self.root / f"scrape{self.night_no}"
        scrape.mkdir()
        for n, b in enumerate(bills):
            (scrape / f"bill_{n}.json").write_text(b if isinstance(b, str) else json.dumps(b))
        for n, v in enumerate(votes):
            (scrape / f"vote_event_{n}.json").write_text(json.dumps(v))
        if self.jurisdiction is not None:
            (scrape / "jurisdiction_ocd-jurisdiction-country:us-state:ga-government.json").write_text(
                json.dumps(self.jurisdiction))
        with contextlib.redirect_stdout(io.StringIO()) as out:
            ts = read_latest_timestamps(self.repo)
            files = load_json_files(scrape, self.errors / "event_archive", self.errors, ts)
            process_and_save(
                "ga", files, self.errors, {"2026": {"name": "2026", "date_folder": "2026-2026"}},
                self.repo / ".windycivi" / "new_sessions_added.txt", self.repo, ts, self.repo,
                first_seen=first_seen,
            )
            # as main.py does after it
            cleanup_placeholders(self.repo, first_seen=first_seen, starts=session_starts(scrape))
        return out.getvalue()

    def bill_dir(self, identifier="HB69"):
        return self.repo / "country:us" / "state:ga" / "sessions" / "2026" / "bills" / identifier

    def meta(self, identifier="HB69"):
        return json.loads((self.bill_dir(identifier) / "metadata.json").read_text())

    def log(self, identifier="HB69"):
        path = self.bill_dir(identifier) / "action_logs.jsonl"
        return [json.loads(l) for l in path.read_text().splitlines()] if path.exists() else []

    def snapshot(self):
        """Every file in the repo -> its bytes."""
        return {str(p.relative_to(self.repo)): p.read_bytes() for p in sorted(self.repo.rglob("*")) if p.is_file()}


class InvalidJson(Nights):
    """invalid_json holds tonight's unreadable files, not every one ever seen."""

    CONFLICT = '<<<<<<<< HEAD:_data/oh/bill_a.json\n{"identifier": "SR 309"}\n========\n' \
               '{"identifier": "SR 309"}\n>>>>>>>> 2caa52d:_data/oh/bill_b.json\n'

    def invalid(self):
        return sorted(p.name for p in (self.errors / "invalid_json").glob("*.json"))

    def test_an_unreadable_file_is_filed_while_it_lasts(self):
        self.night(self.CONFLICT, bill())
        self.assertEqual(self.invalid(), ["bill_0.json"])
        raw = json.loads((self.errors / "invalid_json" / "bill_0.json").read_text())["raw"]
        self.assertTrue(raw.startswith("<<<<<<<< HEAD"))
        self.night(self.CONFLICT, bill())
        self.assertEqual(self.invalid(), ["bill_0.json"])

    def test_gone_once_the_scrape_reads_cleanly(self):
        self.night(self.CONFLICT, bill())
        self.night(bill())
        self.assertEqual(self.invalid(), [])
        self.assertEqual(self.meta()["identifier"], "HB69")

    def test_other_error_folders_are_kept(self):
        (self.errors / "wrong_session").mkdir()
        (self.errors / "wrong_session" / "bill_x.json").write_text("{}")
        self.night(bill())
        self.assertTrue((self.errors / "wrong_session" / "bill_x.json").exists())


class EveryBillEveryNight(Nights):
    def test_new_cosponsor_with_the_same_action_count_updates_metadata(self):
        # GA HB69: a cosponsor added, no new action. The old count skip never saw it.
        self.night(bill())
        sponsors = [{"name": "Rep. A", "primary": True}, {"name": "Rep. B", "primary": False}]
        self.night(bill(sponsorships=sponsors))
        self.assertEqual(self.meta()["sponsorships"], sponsors)
        self.assertEqual(len(self.log()), 1)

    def test_new_version_and_title_fix_update_metadata(self):
        # GA SR3 (a new version) and HR13 (a title fix).
        self.night(bill())
        versions = bill()["versions"] + [{"note": "Substitute", "links": [{"url": "https://x/HB69/2.pdf"}]}]
        self.night(bill(versions=versions, title="A bill, corrected"))
        self.assertEqual(self.meta()["versions"], versions)
        self.assertEqual(self.meta()["title"], "A bill, corrected")

    def test_other_chambers_identical_action_on_a_later_night_is_logged(self):
        # The old description + date pre-filter ignored chamber.
        read = action("Read first time", date="2026-02-01", org=UPPER)
        self.night(bill(actions=[read]))
        twin = action("Read first time", date="2026-02-01", org=LOWER)
        self.night(bill(actions=[read, twin]))
        self.assertEqual([l["chamber"] for l in self.log()], ["upper", "lower"])
        self.assertEqual([a["organization_id"] for a in self.meta()["actions"]], [UPPER, LOWER])

    def test_rewording_on_a_night_with_the_same_count_is_a_correction(self):
        # MT 2026-08-10: "(H) First Reading" -> "(H) 1st Reading", count unchanged.
        self.night(bill(actions=[action("(H) First Reading")]))
        self.night(bill(actions=[action("(H) 1st Reading")]))
        log = self.log()
        self.assertEqual(len(log), 2)
        self.assertEqual(log[0]["id"], log[1]["id"])
        self.assertEqual(log[1]["action"]["description"], "(H) 1st Reading")
        self.assertEqual(log[1]["first_seen"], NIGHTS[1])
        self.assertEqual(self.meta()["actions"][0]["description"], "(H) 1st Reading")

    def test_a_wording_the_source_goes_back_to_is_logged_once_as_current(self):
        # usa-119 H.J.Res. 223: "Passed Senate ... Consent." (12-22) -> "... Consent. (consideration: CR S6841)"
        # (12-29) -> the first wording again (12-31). Readers take the last line per id, which stayed on the
        # middle wording: the flip back was never logged, since its wording was already in the file.
        a, b = "Passed Senate without amendment by Unanimous Consent.", \
            "Passed Senate without amendment by Unanimous Consent. (consideration: CR S6841)"
        self.night(bill(actions=[action(a)]))
        self.night(bill(actions=[action(b)]))
        self.night(bill(actions=[action(a)]))
        log = self.log()
        self.assertEqual([l["action"]["description"] for l in log], [a, b, a])
        self.assertEqual(len({l["id"] for l in log}), 1)  # one action, corrected twice
        self.assertEqual(log[2]["first_seen"], NIGHTS[2])
        before = self.snapshot()
        self.night(bill(actions=[action(a)]))  # and then nothing more
        self.assertEqual([l["action"]["description"] for l in self.log()], [a, b, a])
        self.assertEqual(
            {k: v for k, v in self.snapshot().items() if k.endswith(".jsonl")},
            {k: v for k, v in before.items() if k.endswith(".jsonl")})

    def test_both_wordings_in_tonights_scrape_add_nothing(self):
        # The last line's wording is still in the scrape, so it stays current: nothing to correct.
        self.night(bill(actions=[action("(H) First Reading")]))
        self.night(bill(actions=[action("(H) 1st Reading")]))
        self.night(bill(actions=[action("(H) First Reading"), action("(H) 1st Reading")]))
        self.assertEqual([l["action"]["description"] for l in self.log()], ["(H) First Reading", "(H) 1st Reading"])

    def two_copies(self, new_first):
        # Sartaj's review of #662, 1: two copies of one bill in each scrape (leftovers of a failed scrape) that word
        # an action differently. Each copy saw the other's wording as gone from the scrape, so every night added a
        # line for both, and the log could end on the old wording. Tonight's scrape is every file of the bill.
        old, new = "(H) First Reading", "(H) 1st Reading"
        self.night(bill(actions=[action(old)]))
        copies = [bill(actions=[action(new)]), bill(actions=[action(old)])]
        copies = copies if new_first else copies[::-1]
        self.night(*copies)  # the new wording: one correction
        log = self.log()
        self.assertEqual([l["action"]["description"] for l in log], [old, new])
        self.assertEqual(log[0]["id"], log[1]["id"])
        before = {k: v for k, v in self.snapshot().items() if k.endswith(".jsonl")}
        self.night(*copies)
        self.night(*copies)
        self.assertEqual({k: v for k, v in self.snapshot().items() if k.endswith(".jsonl")}, before)  # nothing more

    def test_two_copies_that_word_an_action_differently_add_nothing_after_the_first_night(self):
        self.two_copies(new_first=True)

    def test_two_copies_in_the_other_order_too(self):
        self.two_copies(new_first=False)

    def test_a_bill_with_a_null_session_is_filed_and_the_others_are_written(self):
        # Sartaj's review of e1d1e7b9f: scrape_action_keys read every file before the session check, so one bill
        # with "legislative_session": null raised TypeError before any bill was written
        self.night(bill("HB70", legislative_session=None), bill())
        self.assertEqual([l["action"]["description"] for l in self.log()], ["Introduced"])
        self.assertFalse(self.bill_dir("HB70").exists())
        self.assertTrue(any((self.errors / "missing_session").iterdir()))

    def test_a_file_the_loop_sets_aside_isnt_read_before_it(self):
        # review of ff1841ecf, 3: the pre-pass read files the loop files away (a session not in the mapping, or not
        # the expected one), so a malformed one (actions that aren't objects) stopped the night before any bill
        self.night(bill("HB70", legislative_session="1999", actions=["not an action"]), bill())
        self.assertEqual([l["action"]["description"] for l in self.log()], ["Introduced"])
        self.assertTrue(any((self.errors / "unknown_session").iterdir()))

    def test_a_plain_rewording_is_logged_as_before(self):
        # A -> B (no flip back): one correction, as before this change, and nothing more on the next night.
        self.night(bill(actions=[action("(H) First Reading")]))
        self.night(bill(actions=[action("(H) 1st Reading")]))
        self.night(bill(actions=[action("(H) 1st Reading")]))
        log = self.log()
        self.assertEqual([l["action"]["description"] for l in log], ["(H) First Reading", "(H) 1st Reading"])
        self.assertEqual(log[0]["id"], log[1]["id"])

    def test_rewording_already_in_the_log_keeps_its_stamp(self):
        # WY HB0144: the backfill logged the rewording; metadata.json still had the
        # old wording. Tonight it takes the new wording and keeps the old stamp.
        self.night(bill(actions=[action("H COW:H Motion to move Bill up")]))
        stamp = self.meta()["actions"][0]["_processing"]
        self.night(bill(actions=[action("H Motion to move Bill up in General File")]))
        meta_path = self.bill_dir() / "metadata.json"
        meta = self.meta()
        meta["actions"] = [dict(meta["actions"][0], description="H COW:H Motion to move Bill up")]
        meta_path.write_text(json.dumps(meta, indent=2))  # as if the old skip had hidden the night
        self.night(bill(actions=[action("H Motion to move Bill up in General File")]))
        self.assertEqual(len(self.log()), 2)
        self.assertEqual(self.meta()["actions"][0]["description"], "H Motion to move Bill up in General File")
        self.assertEqual(self.meta()["actions"][0]["_processing"], stamp)

    def test_new_action_is_stamped_and_bumps_logs_latest_update(self):
        self.night(bill())
        first = self.meta()
        self.night(bill(actions=bill()["actions"] + [action("Referred", date="2026-01-20")]))
        meta = self.meta()
        self.assertEqual(meta["actions"][0]["_processing"], first["actions"][0]["_processing"])
        self.assertIn("log_file_created", meta["actions"][1]["_processing"])
        self.assertIn("logs_latest_update", meta["_processing"])
        self.assertEqual(len(self.log()), 2)

    def test_an_unchanged_night_writes_nothing(self):
        self.night(bill(), bill("HB70"))
        before = self.snapshot()
        mtime = (self.bill_dir() / "metadata.json").stat().st_mtime_ns
        self.night(bill(), bill("HB70"))
        self.assertEqual(self.snapshot(), before)
        self.assertEqual((self.bill_dir() / "metadata.json").stat().st_mtime_ns, mtime)


class ContentStamp(Nights):
    """_processing.content_latest_update: a field the substance builder reads changed (handlers/bill.py,
    CONTENT_FIELDS), with or without a new action. Extract rebuilds the bill's substance.jsonl when it moves."""

    DOC = [{"note": "Committee Report SCR 24-4", "links": [{"url": "https://x/HB69/scr.pdf"}]}]

    def test_a_new_document_with_no_new_action_stamps_the_bill(self):
        # MP HB 24-1: the fix adds committee reports, no new action
        self.night(bill())
        before = self.meta()["_processing"]
        self.night(bill(documents=self.DOC))
        after = self.meta()["_processing"]
        self.assertIn("content_latest_update", after)
        self.assertEqual(after["logs_latest_update"], before["logs_latest_update"])  # its meaning is unchanged
        self.assertEqual(len(self.log()), 1)

    def test_each_field_the_builder_reads_stamps(self):
        changes = {"title": "A bill, corrected", "other_titles": [{"title": "Short title"}], "subject": ["Tax"],
                   "abstracts": [{"abstract": "A summary", "note": ""}], "citations": [{"citation": "27:25-27"}],
                   "versions": bill()["versions"] + [{"note": "Amended", "links": [{"url": "https://x/2.pdf"}]}],
                   "documents": self.DOC, "classification": ["resolution"]}
        self.assertEqual(set(changes), set(H.CONTENT_FIELDS))
        bills = [bill(f"HB{n}") for n in range(len(changes))]
        self.night(*bills)
        self.night(*[dict(b, **{f: v}) for b, (f, v) in zip(bills, changes.items())])
        for n in range(len(changes)):
            self.assertIn("content_latest_update", self.meta(f"HB{n}")["_processing"], list(changes)[n])

    def test_a_new_bill_and_an_unchanged_bill_get_no_stamp(self):
        # the first night after this was added: no bill has the stamp, none gets it, nothing is rebuilt
        self.night(bill())
        self.assertNotIn("content_latest_update", self.meta()["_processing"])
        self.night(bill())
        self.assertNotIn("content_latest_update", self.meta()["_processing"])

    def test_an_unchanged_night_after_a_change_writes_nothing(self):
        self.night(bill())
        self.night(bill(documents=self.DOC))
        before = self.snapshot()
        self.night(bill(documents=self.DOC))
        self.assertEqual(self.snapshot(), before)

    def test_a_field_the_builder_doesnt_read_gets_no_stamp(self):
        self.night(bill())
        self.night(bill(sponsorships=[{"name": "Rep. B", "primary": True}], extras={"x": 1}))
        self.assertNotIn("content_latest_update", self.meta()["_processing"])

    def test_a_field_kept_by_the_guard_is_no_change(self):
        self.night(bill(documents=self.DOC))
        self.night(bill(documents=[]))  # scraper lost it tonight: last night's stays
        self.assertNotIn("content_latest_update", self.meta()["_processing"])

    def test_the_same_other_titles_in_a_new_order_get_no_stamp(self):
        # usa-119 HR1: Congress's scraper returns the same three titles in another order most nights
        titles = [{"title": "Short title"}, {"title": "Official title"}, {"title": "Popular title"}]
        self.night(bill(other_titles=titles))
        self.night(bill(other_titles=titles[::-1]))
        self.assertNotIn("content_latest_update", self.meta()["_processing"])
        self.night(bill(other_titles=titles[1:] + [{"title": "A new title"}]))
        self.assertIn("content_latest_update", self.meta()["_processing"])

    def test_versions_keep_their_order(self):
        two = bill()["versions"] + [{"note": "Amended", "links": [{"url": "https://x/HB69/2.pdf"}]}]
        self.night(bill(versions=two))
        self.night(bill(versions=two[::-1]))
        self.assertIn("content_latest_update", self.meta()["_processing"])

    def test_two_copies_of_a_bill_in_one_scrape_are_stamped_once(self):
        # leftovers of a failed scrape: two different copies of one bill, every night. Each is compared with the
        # bill as it was before the run, so only the night the content really changed stamps it
        other = [{"note": "Fiscal Note", "links": [{"url": "https://x/HB69/fn.pdf"}]}]
        stamps = iter(f"2026-12-0{n}T12:00:00Z" for n in range(1, 10))
        with mock.patch.object(H, "get_current_timestamp", lambda: next(stamps)):
            self.night(bill(documents=other))
            self.night(bill(documents=other), bill(documents=self.DOC))  # the copy read last is metadata.json
            before = self.meta()
            # stamped tonight only if the copy read last differs from last night's bill
            self.assertEqual("content_latest_update" in before["_processing"], before["documents"] != other)
            self.night(bill(documents=other), bill(documents=self.DOC))
            self.night(bill(documents=other), bill(documents=self.DOC))
        self.assertEqual(self.meta(), before)  # same content, same stamp: not rebuilt every night

    def test_the_list_is_what_the_builder_reads(self):
        src = (Path(__file__).resolve().parents[1] / "substance" / "build.py").read_text()
        reads = set(re.findall(r'md\.get\("([a-z_]+)"', src))
        loop = re.search(r'for fname in \(([^)]*)\)', src).group(1)
        reads |= set(re.findall(r'"([a-z_]+)"', loop))
        reads -= {"_processing", "identifier"}  # format's own stamps; the bill's folder
        self.assertEqual(reads, set(H.CONTENT_FIELDS))


class KeepNonEmpty(Nights):
    """Guard (a)."""

    def test_empty_field_keeps_last_nights_value_and_is_recorded(self):
        self.night(bill())
        self.night(bill(sponsorships=[]))  # KY 2026-09-29: no sponsors
        self.assertEqual(self.meta()["sponsorships"], [{"name": "Rep. A", "primary": True}])
        kept = json.loads((self.errors / G.KEPT_FILE).read_text())
        self.assertEqual(kept, {"2026/HB69": {"sponsorships": {"first_kept": NIGHTS[1]}}})

        # Still missing: the file doesn't change (a quiet night's diff stays empty),
        # the printed warning says it's ongoing.
        before = (self.errors / G.KEPT_FILE).read_bytes()
        out = self.night(bill(sponsorships=[]))
        self.assertEqual((self.errors / G.KEPT_FILE).read_bytes(), before)
        self.assertIn("Kept last night's sponsorships on 1 bills", out)

        back = [{"name": "Rep. C", "primary": True}]
        self.night(bill(sponsorships=back))
        self.assertEqual(self.meta()["sponsorships"], back)
        self.assertFalse((self.errors / G.KEPT_FILE).exists())

    def test_missing_field_and_empty_title_are_kept_too(self):
        self.night(bill())
        tonight = bill(title="  ")
        del tonight["versions"]
        self.night(tonight)
        self.assertEqual(self.meta()["title"], "A bill HB69")
        self.assertEqual(self.meta()["versions"], bill()["versions"])

    def test_a_field_that_was_empty_stays_empty(self):
        self.night(bill(documents=[]))
        self.night(bill(documents=[]))
        self.assertEqual(self.meta()["documents"], [])
        self.assertFalse((self.errors / G.KEPT_FILE).exists())

    def test_rewording_after_kept_actions_compares_with_the_kept_list(self):
        self.night(bill(actions=[action("(H) First Reading")]))
        self.night(bill(actions=[]))  # actions kept
        self.assertEqual(len(self.meta()["actions"]), 1)
        self.night(bill(actions=[action("(H) 1st Reading")]))
        log = self.log()
        self.assertEqual(len(log), 2)
        self.assertEqual(log[0]["id"], log[1]["id"])  # a correction, not a new action


class WhitespaceIsTheSameAction(Nights):
    """Guard (b)."""

    def test_line_break_in_a_description_is_not_a_new_action(self):
        self.night(bill(actions=[action("Referred to Committee on Health")]))
        stamp = self.meta()["actions"][0]["_processing"]["log_file_created"]
        self.night(bill(actions=[action("Referred to\nCommittee on  Health")]))
        self.assertEqual(len(self.log()), 1)
        self.assertEqual(len(self.meta()["actions"]), 1)
        self.assertEqual(self.meta()["actions"][0]["_processing"]["log_file_created"], stamp)


class Regression(Nights):
    """Guard (c)."""

    def bills(self, n, empty=0):
        return [bill(f"HB{i}", sponsorships=[] if i < empty else bill()["sponsorships"]) for i in range(n)]

    def test_most_bills_losing_a_field_fires(self):
        self.night(*self.bills(25))
        out = self.night(*self.bills(25, empty=13))  # 52%
        self.assertIn("::warning::", out)
        report = json.loads((self.errors / G.REGRESSION_FILE).read_text())
        self.assertEqual(report, [{"state": "ga", "night": NIGHTS[1], "field": "sponsorships",
                                   "bills_lost": 13, "bills_had": 25}])
        # The run went on and guard (a) kept the sponsors.
        self.assertEqual(self.meta("HB0")["sponsorships"], bill()["sponsorships"])

        # Still broken the next night: last night's kept values count as "had".
        self.night(*self.bills(25, empty=13))
        self.assertEqual(json.loads((self.errors / G.REGRESSION_FILE).read_text())[0]["night"], NIGHTS[2])

        # Fixed: the report goes away.
        self.night(*self.bills(25))
        self.assertFalse((self.errors / G.REGRESSION_FILE).exists())

    def test_half_or_fewer_does_not_fire(self):
        self.night(*self.bills(24))
        out = self.night(*self.bills(24, empty=12))  # exactly 50%
        self.assertNotIn("::warning::", out)
        self.assertFalse((self.errors / G.REGRESSION_FILE).exists())

    def test_too_few_bills_does_not_fire(self):
        self.night(*self.bills(19))
        out = self.night(*self.bills(19, empty=19))
        self.assertNotIn("::warning::", out)
        self.assertFalse((self.errors / G.REGRESSION_FILE).exists())


class VoteKeys(Nights):
    """Guard (d): the writer's vote key findings, kept VOTE_KEY_NIGHTS days."""

    def finish(self, night, findings):
        guards = G.BillGuards(self.errors, "il", night)
        guards.vote_keys.extend(findings)
        with contextlib.redirect_stdout(io.StringIO()) as out:
            guards.finish()
        path = self.errors / G.VOTE_KEY_FILE
        return out.getvalue(), json.loads(path.read_text()) if path.exists() else None

    def days_ago(self, n, hour=10):
        return (datetime.now(timezone.utc) - timedelta(days=n)).replace(hour=hour, minute=0, second=0, microsecond=0).isoformat()

    def renamed(self, bill):
        return {"kind": "renamed_key", "bill": bill, "id": "x", "old_key": "http://a/1", "new_key": "https://a/1"}

    def test_findings_warn_and_stay_a_week(self):
        first = self.days_ago(6)
        out, report = self.finish(first, [self.renamed("HB1")])
        self.assertIn("::warning::Vote keys: 1 IL vote(s) tonight show renamed_key", out)
        self.assertEqual(report, [{**self.renamed("HB1"), "state": "il", "night": first}])
        # A re-run of the same scrape replaces its own entries, not doubles them.
        self.assertEqual(self.finish(first, [self.renamed("HB1")])[1], report)
        # Another run the same day (IL's are started by hand) keeps the first one's.
        same_day = self.days_ago(6, hour=18)
        self.assertEqual(len(self.finish(same_day, [self.renamed("HB2")])[1]), 2)
        # So does re-formatting an older scrape, and a quiet night.
        self.assertEqual(len(self.finish(self.days_ago(9), [])[1]), 2)
        out, report = self.finish(self.days_ago(0), [])
        self.assertNotIn("::warning::", out)
        self.assertEqual(len(report), 2)

    def likely(self, bill, rule="added_day"):
        return {"kind": "likely_rename", "bill": bill, "path": f"country:us/state:il/sessions/104th/bills/{bill}",
                "id": "x", "old_ids": ["x"], "new_id": "x~1", "old_key": "K", "new_key": "K_2026-02-05",
                "rule": rule, "vote": "identical", "first_seen": "2026-12-16T00:43:28+00:00"}

    def renames(self):
        path = self.errors.parent / G.RENAMES_FILE
        return [json.loads(l) for l in path.read_text().splitlines()] if path.exists() else []

    def test_likely_renames_get_one_line_per_night_and_a_count_per_rule(self):
        night = self.days_ago(0)
        found = [self.likely(f"HB{n}") for n in range(1, 61)] + [self.likely("SB1", "added_part"), self.renamed("HB9999")]
        out, report = self.finish(night, found)
        self.assertEqual(out.count("likely renamed vote(s)"), 1)
        self.assertIn("::warning::At least 61 likely renamed vote(s) in IL tonight (61 new line(s) in .windycivi/vote_key_renames.jsonl); "
                      "the one-time relabel (actions/format/relabel_vote_keys.py, one commit per repo on an OK) fixes them", out)
        # Their own kind: main's renamed_key findings keep their own 50.
        self.assertIn({**self.renamed("HB9999"), "state": "il", "night": night}, report)
        # One summary entry: "more" beyond the 50 listed (the digest counts it) and the night's count per rule.
        self.assertIn({"kind": "likely_rename", "more": 11, "by_rule": {"added_day": 60, "added_part": 1}, "state": "il", "night": night}, report)
        self.assertEqual(len([e for e in report if e["kind"] == "likely_rename"]), 51)
        out, report = self.finish(self.days_ago(0, hour=18), [self.likely("SB2")])
        self.assertIn({"kind": "likely_rename", "more": 0, "by_rule": {"added_day": 1}, "state": "il", "night": self.days_ago(0, hour=18)}, report)

    def test_the_renames_file_keeps_every_pair_once_and_forever(self):
        self.finish(self.days_ago(30), [self.likely(f"HB{n}") for n in range(1, 61)])  # no cap
        entries = self.renames()
        self.assertEqual(len(entries), 60)
        self.assertEqual({k: entries[0][k] for k in ("path", "bill", "session", "old_key", "new_key", "rule", "vote", "night", "old_ids", "new_id", "state")},
                         {"path": "country:us/state:il/sessions/104th/bills/HB1", "bill": "HB1", "session": "104th", "old_key": "K",
                          "new_key": "K_2026-02-05", "rule": "added_day", "vote": "identical", "night": "2026-12-16T00:43:28Z",
                          "old_ids": ["x"], "new_id": "x~1", "state": "il"})
        raw = (self.errors.parent / G.RENAMES_FILE).read_bytes()
        # A re-run of that scrape, a re-format of it later, and quiet nights add nothing and remove nothing (no
        # expiry: the pair is pending until the relabel lists it).
        out, _ = self.finish(self.days_ago(30), [self.likely(f"HB{n}") for n in range(1, 61)])
        self.assertIn("(0 new line(s) in", out)
        self.finish(self.days_ago(1), [self.likely("HB1")])
        self.finish(self.days_ago(0), [])
        self.assertEqual((self.errors.parent / G.RENAMES_FILE).read_bytes(), raw)
        # A new pair is appended after the others.
        self.finish(self.days_ago(0, hour=18), [self.likely("HB61")])
        self.assertEqual([e["bill"] for e in self.renames()][-2:], ["HB60", "HB61"])

    def test_the_renames_file_night_is_always_a_utc_stamp(self):
        stamp = re.compile(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ")
        cases = [("2026-12-16T00:43:28-05:00", None, "2026-12-16T05:43:28Z"),  # offsets become UTC
                 ("2026-12-16T00:43:28Z", None, "2026-12-16T00:43:28Z"),
                 ("2026-12-16T00:43:28", None, "2026-12-16T00:43:28Z"),  # no offset: taken as UTC
                 ("not a time", "2026-12-17T01:02:03+00:00", "2026-12-17T01:02:03Z"),  # unreadable: the run's night
                 (None, None, None)]  # neither: the run's own time
        for n, (first_seen, night, want) in enumerate(cases):
            guards = G.BillGuards(self.errors, "il", night)
            guards.vote_keys.append({**self.likely(f"HB{n}"), "first_seen": first_seen})
            with contextlib.redirect_stdout(io.StringIO()):
                guards.finish()
            got = self.renames()[-1]["night"]
            self.assertRegex(got, stamp)
            if want:
                self.assertEqual(got, want)
            else:
                self.assertEqual(got, G._utc(guards.started))
                self.assertLess(abs(datetime.now(timezone.utc) - datetime.fromisoformat(got.replace("Z", "+00:00"))), timedelta(minutes=5))

    def test_a_line_that_doesnt_read_is_skipped_with_a_warning_never_fatal(self):
        good = json.dumps({"path": "country:us/state:il/sessions/104th/bills/HB1", "old_key": "K", "new_key": "K_2026-02-05"})
        path = self.errors.parent / G.RENAMES_FILE
        for label, content in (("blank", good + "\n\n"), ("torn", good + "\n" + good[:20]), ("not an object", "[1]\n" + good + "\n"),
                               ("no final newline", good)):
            with self.subTest(label):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
                out, _ = self.finish(self.days_ago(0), [])  # a quiet night
                self.assertEqual(path.read_text(), content)  # left as it was, for a person to fix
                self.assertEqual("::warning::vote_key_renames.jsonl line" in out, label != "no final newline")
                out, _ = self.finish(self.days_ago(0, hour=18), [self.likely("HB1"), self.likely("HB2")])
                after = path.read_text()
                self.assertTrue(after.startswith(content) and after.endswith("\n"))
                # HB1 is known (from the good line), HB2 is appended on a line of its own.
                self.assertIn("(1 new line(s) in", out)
                self.assertEqual(json.loads(after.splitlines()[-1])["bill"], "HB2")

    def test_a_key_with_a_unicode_line_separator_stays_one_line(self):
        # json.dumps(ensure_ascii=False) writes U+2028 and U+0085 raw; str.splitlines() would split the line there,
        # skip both halves and append the pair again every night.
        odd = {**self.likely("HB1"), "new_key": "K_2026-02-05\u2028\u0085x"}
        self.finish(self.days_ago(1), [odd])
        raw = (self.errors.parent / G.RENAMES_FILE).read_bytes()
        out, _ = self.finish(self.days_ago(0), [odd])
        self.assertIn("(0 new line(s) in", out)
        self.assertNotIn("doesn't read as a pair", out)
        self.assertEqual((self.errors.parent / G.RENAMES_FILE).read_bytes(), raw)

    def test_a_pair_with_ambiguous_keys_is_one_line_per_candidate(self):
        both = ["K_2026-02-05", "K_2026-02-05_2"]
        found = [{**self.likely("HB1"), "new_key": k, "new_keys": both, "vote": "ambiguous"} for k in both]
        out, _ = self.finish(self.days_ago(0), found)
        # One vote, two candidate keys: the warning counts votes.
        self.assertIn("At least 1 likely renamed vote(s)", out)
        self.assertIn("1 of them are ambiguous (2 candidate keys", out)
        self.assertEqual([(e["new_key"], e["new_keys"], e["vote"]) for e in self.renames()], [(k, both, "ambiguous") for k in both])
        # Main's per-kind line leaves likely_rename to its own line.
        self.assertNotIn("show likely_rename", out)

    def test_no_likely_rename_no_file(self):
        out, _ = self.finish(self.days_ago(0), [self.renamed("HB1")])
        self.assertNotIn("likely renamed vote", out)
        self.assertFalse((self.errors.parent / G.RENAMES_FILE).exists())

    def test_old_findings_age_out(self):
        self.finish(self.days_ago(8), [self.renamed("HB1")])
        self.assertIsNone(self.finish(self.days_ago(0), [])[1])

    def test_a_state_wide_rename_keeps_50_and_counts_the_rest(self):
        night = self.days_ago(0)
        out, report = self.finish(night, [self.renamed(f"HB{n}") for n in range(1, 1201)])
        self.assertIn("1200 IL vote(s) tonight show renamed_key", out)
        self.assertEqual(len(report), G.VOTE_KEY_CAP + 1)
        self.assertIn({"kind": "renamed_key", "more": 1150, "state": "il", "night": night}, report)

    def test_the_nightly_writes_what_the_vote_writer_found(self):
        # The whole path: vote files in a scrape -> append_votes -> guards.finish().
        def vote(key):
            return {"identifier": "", "motion_text": "Do Pass", "start_date": "2026-01-14", "result": "pass",
                    "organization": UPPER, "legislative_session": "2026", "bill_identifier": "HB69",
                    "dedupe_key": key, "counts": [{"option": "yes", "value": 3}], "votes": []}
        self.night(bill(), votes=[vote("http://ga.gov/v/1")])
        self.night(bill(), votes=[vote("https://ga.gov/v/1")])
        [found] = json.loads((self.errors / G.VOTE_KEY_FILE).read_text())
        self.assertEqual((found["kind"], found["bill"], found["old_key"]), ("renamed_key", "HB69", "http://ga.gov/v/1"))



class RelabelledKeyReturns(Nights):
    """After the one-time relabel, an old key that comes back is flagged: a finding and a line in
    .windycivi/vote_key_returns.jsonl. The log is written as main writes it."""

    K, N = "S1270_upper_SBA", "S1270_upper_SBA_2026-01-14"
    PATH = "country:us/state:ga/sessions/2026/bills/HB69"

    def vote(self, key, yes=3):
        return {"identifier": "", "motion_text": "Do Pass", "start_date": "2026-01-14", "result": "pass",
                "organization": UPPER, "legislative_session": "2026", "bill_identifier": "HB69",
                "dedupe_key": key, "counts": [{"option": "yes", "value": yes}], "votes": []}

    def manifest(self, *lines, name="2026-12-02-vote-keys-abc1234.jsonl", raw=""):
        folder = self.repo / ".windycivi" / G.RELABELS_DIR
        folder.mkdir(parents=True, exist_ok=True)
        (folder / name).write_text("".join(json.dumps(l) + "\n" for l in lines) + raw, encoding="utf-8")

    def relabelled(self, old=None, new=None, path=None, action="relabelled"):
        return {"path": path or self.PATH, "old_key": old or self.K, "new_key": new or self.N, "action": action,
                "night": "2026-12-01T10:00:00Z"}

    def returns(self):
        path = self.repo / ".windycivi" / G.RETURNS_FILE
        return [json.loads(l) for l in path.read_text(encoding="utf-8").split("\n") if l] if path.exists() else []

    def findings(self):
        path = self.errors / G.VOTE_KEY_FILE
        return [f for f in json.loads(path.read_text()) if f.get("kind") == G.RETURNED] if path.exists() else []

    def vote_log(self):
        return (self.bill_dir() / "vote_event_logs.jsonl").read_bytes()

    def test_a_relabelled_old_key_that_comes_back_is_flagged_and_logged_as_main_logs_it(self):
        self.night(bill(), votes=[self.vote(self.N)])  # after the relabel: the vote reads under N
        self.manifest(self.relabelled())
        out = self.night(bill(), votes=[self.vote(self.N), self.vote(self.K)])  # the scraper sends K again
        self.assertIn("::warning::1 relabelled old vote key(s) came back in GA tonight (1 new line(s) in "
                      ".windycivi/vote_key_returns.jsonl)", out)
        self.assertNotIn("show relabelled_key_returned", out)  # not on main's per-kind line too
        [line] = self.returns()
        logged = [json.loads(l) for l in self.vote_log().decode().split("\n") if l]
        self.assertEqual(line, {"bill": "HB69", "id": logged[-1]["id"], "new_key": self.N, "night": "2026-12-02T10:00:00Z",
                                "old_key": self.K, "path": self.PATH, "session": "2026", "state": "ga", "vote": "identical"})
        self.assertEqual(list(line), sorted(line))
        [found] = self.findings()
        self.assertEqual({k: found[k] for k in ("kind", "path", "bill", "old_key", "new_key", "id", "vote", "state")},
                         {"kind": G.RETURNED, "path": self.PATH, "bill": "HB69", "old_key": self.K, "new_key": self.N,
                          "id": logged[-1]["id"], "vote": "identical", "state": "ga"})
        # The same scrape again: K matches its own line, nothing is logged, nothing new is flagged.
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K)])
        self.assertEqual(len(self.returns()), 1)
        # A correction under K is logged under K's id and flagged again, on its own night, as "differs".
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K, yes=4)])
        self.assertEqual([(r["night"], r["vote"]) for r in self.returns()],
                         [("2026-12-02T10:00:00Z", "identical"), ("2026-12-04T10:00:00Z", "differs")])
        # Main's writer, no manifest: the same nights give the same log bytes.
        mine = self.vote_log()
        other = Nights("setUp"); other.setUp()
        try:
            for votes in ([self.vote(self.N)], [self.vote(self.N), self.vote(self.K)], [self.vote(self.N), self.vote(self.K)],
                          [self.vote(self.N), self.vote(self.K, yes=4)]):
                other.night(bill(), votes=votes)
            self.assertEqual((other.bill_dir() / "vote_event_logs.jsonl").read_bytes(), mine)
            self.assertFalse((other.repo / ".windycivi" / G.RETURNS_FILE).exists())
        finally:
            other.tearDown()

    def test_no_manifest_no_return_and_only_relabelled_lines_of_this_bill_count(self):
        self.night(bill(), votes=[self.vote(self.N)])
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K)])
        self.assertEqual((self.returns(), self.findings()), ([], []))  # no manifest: nothing
        self.manifest(self.relabelled(action="kept"), self.relabelled(action="declined"),
                      self.relabelled(path="country:us/state:ga/sessions/2026/bills/HB70"),
                      self.relabelled(old="Other_key"))
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K, yes=5)])
        self.assertEqual(self.returns(), [])

    def test_a_return_with_no_line_under_the_new_key(self):
        self.manifest(self.relabelled())
        self.night(bill(), votes=[self.vote(self.K)])
        self.assertEqual([r["vote"] for r in self.returns()], ["no_line"])

    def test_manifests_read_by_name_a_later_line_wins_and_bad_ones_never_stop_the_night(self):
        folder = self.repo / ".windycivi" / G.RELABELS_DIR
        self.manifest(self.relabelled(new="first"), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.manifest(self.relabelled(), name="2026-12-02-vote-keys-bbbbbbb.jsonl", raw="not json\n[1]\n")
        (folder / "2026-12-03-vote-keys-ccccccc.jsonl").write_bytes(b"\xff\xfe not utf-8")
        with contextlib.redirect_stdout(io.StringIO()) as out:
            got = G.read_relabelled(folder)
        self.assertEqual(got, {self.PATH: {self.K: self.N}})
        self.assertIn("2026-12-02-vote-keys-bbbbbbb.jsonl line 2 doesn't read", out.getvalue())
        self.assertIn("2026-12-03-vote-keys-ccccccc.jsonl doesn't read", out.getvalue())
        self.assertEqual(G.read_relabelled(self.repo / "nowhere"), {})
        self.night(bill(), votes=[self.vote(self.K)])  # the night still runs and flags it
        self.assertEqual(len(self.returns()), 1)

    def test_a_chain_reports_the_final_key_and_a_loop_ends(self):
        M = self.N + "_2"
        self.manifest(self.relabelled(), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.manifest(self.relabelled(old=self.N, new=M), name="2026-12-02-vote-keys-bbbbbbb.jsonl")
        folder = self.repo / ".windycivi" / G.RELABELS_DIR
        self.assertEqual(G.read_relabelled(folder), {self.PATH: {self.K: M, self.N: M}})
        self.night(bill(), votes=[self.vote(M), self.vote(self.K)])
        self.assertEqual([(r["old_key"], r["new_key"], r["vote"]) for r in self.returns()], [(self.K, M, "identical")])
        # A loop: M -> K makes K live again, and N and M old keys of K.
        self.manifest(self.relabelled(old=M, new=self.K), name="2026-12-03-vote-keys-ccccccc.jsonl")
        self.assertEqual(G.read_relabelled(folder), {self.PATH: {self.N: self.K, M: self.K}})

    def folder(self):
        return self.repo / ".windycivi" / G.RELABELS_DIR

    def test_a_relabel_undone_leaves_the_live_key_unflagged(self):
        # K -> N, later N -> K: K is live, N the old key. A correction of K is no return.
        self.manifest(self.relabelled(), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.manifest(self.relabelled(old=self.N, new=self.K), name="2026-12-02-vote-keys-bbbbbbb.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {self.PATH: {self.N: self.K}})
        self.night(bill(), votes=[self.vote(self.K)])
        self.night(bill(), votes=[self.vote(self.K, yes=9)])
        self.assertEqual(self.returns(), [])

    def test_a_chain_out_of_order_leaves_the_middle_key_live(self):
        # N -> M first, then K -> N: K's lines are under N, and N is live again.
        M = self.N + "_2"
        self.manifest(self.relabelled(old=self.N, new=M), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.manifest(self.relabelled(), name="2026-12-02-vote-keys-bbbbbbb.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {self.PATH: {self.K: self.N}})

    def test_a_later_kept_line_drops_the_old_key(self):
        # K -> N relabelled; K came back; a person kept K (a later kept line): its later corrections aren't flagged.
        self.manifest(self.relabelled(), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K)])
        self.manifest(dict(self.relabelled(action="kept"), night="2026-12-03T10:00:00Z", settles_return=True),
                      name="2026-12-03-vote-keys-ccccccc.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {})
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K, yes=7)])
        self.assertEqual(len(self.returns()), 1)
        # A kept line for another pair of K's (a decision's D2) leaves K -> N alone.
        self.manifest(self.relabelled(new=self.N + "_2", action="kept"), self.relabelled(),
                      name="2026-12-03-vote-keys-ccccccc.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {self.PATH: {self.K: self.N}})

    def rebuilt(self, votes, night=1):
        """NIGHTS[night]'s scrape formatted again, as a rebuild does."""
        module = sys.modules[type(self).__module__]
        with mock.patch.object(module, "NIGHTS", [NIGHTS[night]] * len(NIGHTS)):
            return self.night(bill(), votes=votes)

    def test_a_return_logged_again_after_its_settle_names_the_settling_manifest(self):
        self.night(bill(), votes=[self.vote(self.N)])
        self.manifest(self.relabelled(), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        old_scrape = [self.vote(self.N), self.vote(self.K, yes=5)]
        self.night(bill(), votes=old_scrape)
        [r] = self.returns()
        self.assertNotIn("after_settle", r)

        def settle(name):  # as the relabel tool does: K's lines go to N under N's id, and a settles_return line
            path = self.bill_dir() / "vote_event_logs.jsonl"
            lines = [json.loads(l) for l in path.read_text().split("\n") if l]
            n_id = next(l["id"] for l in lines if l["vote_event"]["dedupe_key"] == self.N)
            for l in lines:
                if l["vote_event"]["dedupe_key"] == self.K:
                    l["vote_event"]["dedupe_key"], l["id"] = self.N, n_id
            path.write_text("".join(L.dumps(l) + "\n" for l in lines))
            self.manifest(dict(self.relabelled(), settles_return=True, night=r["night"]), name=name)

        settle("2026-12-05-vote-keys-bbbbbbb.jsonl")
        self.assertEqual(len(L.read_votes(self.bill_dir() / "vote_event_logs.jsonl")), 1)
        self.rebuilt(old_scrape)  # a rebuild re-formats the same old scrape: the same night
        self.assertEqual(len(L.read_votes(self.bill_dir() / "vote_event_logs.jsonl")), 2)  # read twice again
        again = self.returns()
        self.assertEqual([x.get("after_settle") for x in again], [None, "2026-12-05-vote-keys-bbbbbbb.jsonl"])
        self.assertEqual({k: v for k, v in again[1].items() if k != "after_settle"}, {**r, "id": again[1]["id"]})
        self.rebuilt(old_scrape)  # once more, before another settle: nothing new
        self.assertEqual(len(self.returns()), 2)
        settle("2026-12-07-vote-keys-ccccccc.jsonl")  # a second settle, then the same re-format
        self.rebuilt(old_scrape)
        self.assertEqual([x.get("after_settle") for x in self.returns()],
                         [None, "2026-12-05-vote-keys-bbbbbbb.jsonl", "2026-12-07-vote-keys-ccccccc.jsonl"])

    def test_a_later_night_after_a_settle_is_a_plain_return(self):
        self.night(bill(), votes=[self.vote(self.N)])
        self.manifest(self.relabelled(), dict(self.relabelled(), settles_return=True, night="2026-12-01T10:00:00Z"))
        self.night(bill(), votes=[self.vote(self.N), self.vote(self.K)])  # 12-02: after the settle's night
        [r] = self.returns()
        self.assertNotIn("after_settle", r)

    def test_a_return_isnt_also_reported_as_a_renamed_key(self):
        # Keys of one form (NJ's dated ones): main's writer reports the returned line as renamed_key N -> K too.
        K, N = "S1270_upper_SBA_2026-01-13", "S1270_upper_SBA_2026-01-14"
        self.night(bill(), votes=[self.vote(N)])
        self.manifest(self.relabelled(old=K, new=N))
        out = self.night(bill(), votes=[self.vote(K)])
        kinds = [f["kind"] for f in json.loads((self.errors / G.VOTE_KEY_FILE).read_text())]
        self.assertEqual(kinds, [G.RETURNED])
        self.assertNotIn("renamed_key", out)
        other = Nights("setUp"); other.setUp()  # main's writer does report it
        try:
            other.night(bill(), votes=[self.vote(N)])
            other.night(bill(), votes=[self.vote(K)])
            self.assertIn("renamed_key", [f["kind"] for f in json.loads((other.errors / G.VOTE_KEY_FILE).read_text())])
        finally:
            other.tearDown()

    def test_a_settle_line_maps_the_old_key_to_its_key_now_and_keeps_the_chain(self):
        # K -> N, then N -> M; a settle line for the stale return (K, N) mustn't make N live again.
        M = self.N + "_2"
        self.manifest(self.relabelled(), name="2026-12-01-vote-keys-aaaaaaa.jsonl")
        self.manifest(self.relabelled(old=self.N, new=M), name="2026-12-02-vote-keys-bbbbbbb.jsonl")
        self.manifest(dict(self.relabelled(), settles_return=True), dict(self.relabelled(new=M), settles_return=True),
                      name="2026-12-03-vote-keys-ccccccc.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {self.PATH: {self.K: M, self.N: M}})

    def test_only_manifest_named_files_are_read(self):
        self.manifest(self.relabelled(), name="hand-fix.jsonl")
        self.assertEqual(G.read_relabelled(self.folder()), {})

    def test_a_relabelled_line_without_its_path_or_keys_warns(self):
        self.manifest({"action": "relabelled", "old_key": self.K}, self.relabelled())
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            got = G.read_relabelled(self.folder())
        self.assertEqual(got, {self.PATH: {self.K: self.N}})
        self.assertIn("line 1 doesn't read", out.getvalue())

    def test_a_deeply_nested_manifest_line_is_skipped_not_fatal(self):
        self.manifest(self.relabelled(), raw="[" * 200000 + "\n")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(G.read_relabelled(self.folder()), {self.PATH: {self.K: self.N}})
        self.assertIn("line 2 doesn't read", out.getvalue())

    def test_a_reader_that_raises_is_a_warning_and_the_night_goes_on(self):
        self.manifest(self.relabelled())
        with mock.patch.object(G, "read_relabelled", side_effect=MemoryError):
            out = self.night(bill(), votes=[self.vote(self.K)])
        self.assertIn("couldn't be read (MemoryError)", out)
        self.assertTrue((self.bill_dir() / "vote_event_logs.jsonl").exists())

    def test_a_returns_file_with_a_torn_utf8_byte_is_not_fatal(self):
        self.manifest(self.relabelled())
        path = self.repo / ".windycivi" / G.RETURNS_FILE
        path.write_bytes(b'{"old_key": "caf\xc3')
        out = self.night(bill(), votes=[self.vote(self.K)])
        self.assertIn("vote_key_returns.jsonl line 1 doesn't read as a return", out)
        raw = path.read_bytes().split(b"\n")
        self.assertEqual((raw[0], json.loads(raw[1])["old_key"]), (b'{"old_key": "caf\xc3', self.K))

    def test_a_torn_byte_inside_a_string_is_an_unreadable_line_in_both_files(self):
        # "é" cut to \xc3 inside a key: the line must not read as a pair (a replaced character would make it a
        # second, different pair, and the relabel tool's strict read would then fail on the file).
        good = {"path": "country:us/state:nj/sessions/222/bills/S1", "old_key": "Café", "new_key": "Café_2026",
                "night": "2026-12-01T00:00:00Z"}
        for name in (G.RENAMES_FILE, G.RETURNS_FILE):
            with self.subTest(name=name):
                path = self.repo / ".windycivi" / name
                path.parent.mkdir(parents=True, exist_ok=True)
                torn = (json.dumps(good, ensure_ascii=False, sort_keys=True) + "\n").encode().replace("é".encode(), b"\xc3", 1)
                path.write_bytes(torn)
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    n = G.BillGuards._append_new(path, name, [good], lambda e: (e.get("path"), e.get("old_key"), e.get("new_key")))
                self.assertIn(f"{name} line 1 doesn't read", out.getvalue())
                self.assertEqual(n, 1)  # the good pair is appended once, the torn line kept for a person
                self.assertTrue(path.read_bytes().startswith(torn))
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(G.BillGuards._append_new(path, name, [good], lambda e: (e.get("path"), e.get("old_key"), e.get("new_key"))), 0)

    def test_a_returns_file_that_cant_be_appended_to_is_a_warning(self):
        self.manifest(self.relabelled())
        real = open
        def refuse(file, mode="r", *a, **k):
            if str(file).endswith(G.RETURNS_FILE) and "a" in mode:
                raise PermissionError("read-only")
            return real(file, mode, *a, **k)
        with mock.patch("builtins.open", refuse):
            out = self.night(bill(), votes=[self.vote(self.K)])
        self.assertIn("vote_key_returns.jsonl couldn't be appended to (PermissionError)", out)
        self.assertTrue((self.bill_dir() / "vote_event_logs.jsonl").exists())

    def test_a_returned_check_that_raises_is_a_warning_and_the_log_is_written(self):
        self.manifest(self.relabelled())
        with mock.patch.object(L, "_returned", side_effect=KeyError("x")):
            out = self.night(bill(), votes=[self.vote(self.K)])
        self.assertIn("returned old keys couldn't be checked (KeyError)", out)
        self.assertEqual(self.returns(), [])
        self.assertTrue((self.bill_dir() / "vote_event_logs.jsonl").exists())

    def test_an_old_key_line_under_the_new_keys_id_is_no_return(self):
        # NC's old form with changed counts lands under N's id: readers read it as a version of N.
        K, N = "[H]-285", "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/H/285"
        vote = lambda key, yes: {**self.vote(key, yes), "identifier": "RC 285"}
        self.night(bill(), votes=[vote(N, 3)])
        self.manifest(self.relabelled(old=K, new=N))
        self.night(bill(), votes=[vote(K, 4)])
        self.assertEqual(len(L.read_votes(self.bill_dir() / "vote_event_logs.jsonl")), 1)
        self.assertEqual(self.returns(), [])

    def test_the_returns_file_keeps_a_bad_line_and_starts_a_fresh_one_after_a_missing_newline(self):
        self.manifest(self.relabelled())
        path = self.repo / ".windycivi" / G.RETURNS_FILE
        path.write_text('{"torn', encoding="utf-8")
        out = self.night(bill(), votes=[self.vote(self.K)])
        self.assertIn("vote_key_returns.jsonl line 1 doesn't read", out)
        raw = path.read_text(encoding="utf-8").split("\n")
        self.assertEqual((raw[0], json.loads(raw[1])["old_key"], raw[2]), ('{"torn', self.K, ""))


def _case_sensitive_disk() -> bool:
    """macOS disks ignore case: there "SJRes204" and "SJRES204" are one folder, so
    the tests that need both run only where case matters (the Linux CI runner, or
    a case-sensitive disk image locally)."""
    with tempfile.TemporaryDirectory() as tmp:
        (Path(tmp) / "a").mkdir()
        return not (Path(tmp) / "A").exists()


CASE_SENSITIVE = _case_sensitive_disk()


class VotesFindTheirBill(Nights):
    """A vote is filed under the bill whose identifier matches ignoring case and
    spaces. U.S. Senate roll calls name "SJRes 204", the bill scraper "SJRES 204":
    109 placeholder folders in usa-119 on 2026-12-12, 14 votes in them and not in
    their bill."""

    def vote(self, bill_identifier, identifier="us-2026-upper-292", start="2026-12-03T23:27:00+00:00", yes=36):
        return {"identifier": identifier, "motion_text": "On the Motion to Proceed", "start_date": start,
                "result": "fail", "organization": UPPER, "legislative_session": "2026",
                "bill_identifier": bill_identifier, "counts": [{"option": "yes", "value": yes}], "votes": []}

    def folders(self):
        bills = self.repo / "country:us" / "state:ga" / "sessions" / "2026" / "bills"
        return sorted(os.listdir(bills))  # the names as written, whatever the disk does with case

    def votes(self, folder):
        path = self.bill_dir(folder) / "vote_event_logs.jsonl"
        return [json.loads(l) for l in path.read_text(encoding="utf-8").split("\n") if l] if path.exists() else []

    def test_mixed_case_vote_goes_to_the_bill(self):
        out = self.night(bill("SJRES 204"), votes=[self.vote("SJRes 204")])
        self.assertEqual(self.folders(), ["SJRES204"])
        [line] = self.votes("SJRES204")
        self.assertEqual(line["vote_event"]["bill_identifier"], "SJRes 204")  # the scrape's own words, kept
        self.assertFalse((self.bill_dir("SJRES204") / "placeholder.json").exists())
        self.assertIn("1 vote(s) filed under a bill whose identifier differs only in case or spaces", out)

    def test_spaces_are_ignored_too(self):
        self.night(bill("HCONRES 14"), votes=[self.vote("H CON RES 14")])
        self.assertEqual(self.folders(), ["HCONRES14"])
        self.assertEqual(len(self.votes("HCONRES14")), 1)

    def test_a_vote_with_no_bill_is_still_a_placeholder(self):
        self.night(bill("SJRES 204"), votes=[self.vote("SJRes 999", identifier="us-2026-upper-300")])
        self.assertEqual(self.folders(), ["SJRES204", "SJRes999"])
        placeholder = json.loads((self.bill_dir("SJRes999") / "placeholder.json").read_text())
        self.assertEqual(placeholder, {"identifier": "SJRes 999", "placeholder": True})
        self.assertEqual(len(self.votes("SJRes999")), 1)
        self.assertEqual(self.votes("SJRES204"), [])

    def test_the_bills_own_spelling_and_the_mixed_case_one_are_one_vote_log(self):
        # Votes naming the bill both ways on one night: one log, one call to the log
        # rules, so the vote isn't logged twice.
        self.night(bill("SJRES 204"), votes=[self.vote("SJRes 204"), self.vote("SJRES 204")])
        self.assertEqual(self.folders(), ["SJRES204"])
        self.assertEqual(len(self.votes("SJRES204")), 1)

    def test_a_bill_new_tonight_gets_its_vote(self):
        # Votes are filed after every bill of the scrape is written, whatever the
        # order of the files.
        self.night(bill("HB69"))
        self.night(bill("HB69"), bill("SRES 12"), votes=[self.vote("SRes 12", identifier="us-2026-upper-5")])
        self.assertEqual(self.folders(), ["HB69", "SRES12"])
        self.assertEqual(len(self.votes("SRES12")), 1)

    def test_the_next_night_adds_nothing(self):
        self.night(bill("SJRES 204"), votes=[self.vote("SJRes 204")])
        log = (self.bill_dir("SJRES204") / "vote_event_logs.jsonl").read_bytes()
        self.night(bill("SJRES 204"), votes=[self.vote("SJRes 204")])
        self.assertEqual((self.bill_dir("SJRES204") / "vote_event_logs.jsonl").read_bytes(), log)
        self.assertEqual(self.folders(), ["SJRES204"])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_two_bills_differing_only_in_case_are_never_merged(self):
        self.night(bill("HB 1"), bill("Hb 1"), votes=[self.vote("hB 1", identifier="ga-1")])
        self.assertEqual(self.folders(), ["HB1", "Hb1", "hB1"])
        self.assertEqual(self.votes("HB1"), [])
        self.assertEqual(self.votes("Hb1"), [])
        self.assertEqual(len(self.votes("hB1")), 1)
        self.assertTrue((self.bill_dir("hB1") / "placeholder.json").exists())
        # An exact match is still an exact match.
        self.night(bill("HB 1"), bill("Hb 1"), votes=[self.vote("Hb 1", identifier="ga-2")])
        self.assertEqual(len(self.votes("Hb1")), 1)

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_after_the_fix_votes_go_to_the_bill_not_the_old_placeholder(self):
        # usa-119 as it is: a placeholder folder from earlier nights beside the real
        # bill. Tonight's votes go to the bill: one only the placeholder had (the 14),
        # and one the bill has 12 h early (the 101; Congress's AM/PM fix), which is
        # logged as a correction of the bill's line. The old folder holds no votes
        # here, so the cleanup just removes it.
        self.night(bill("SJRES 204"), votes=[self.vote("SJRES 204", identifier="us-2026-upper-286",
                                                       start="2026-12-02T07:44:00+00:00")])
        [early] = self.votes("SJRES204")
        ghost = self.bill_dir("SJRes204")
        ghost.mkdir()
        (ghost / "placeholder.json").write_text(json.dumps({"identifier": "SJRes 204", "placeholder": True}))
        self.night(bill("SJRES 204"), votes=[
            self.vote("SJRes 204"),
            self.vote("SJRes 204", identifier="us-2026-upper-286", start="2026-12-02T19:44:00+00:00"),
        ])
        lines = self.votes("SJRES204")
        self.assertEqual(len(lines), 3)
        self.assertEqual(lines[1]["id"], early["id"])  # a correction keeps the id
        self.assertEqual(lines[1]["vote_event"]["start_date"], "2026-12-02T19:44:00+00:00")
        self.assertEqual(lines[2]["vote_event"]["identifier"], "us-2026-upper-292")
        self.assertEqual(self.folders(), ["SJRES204"])

    def tracking(self):
        path = self.errors / "orphaned_placeholders_tracking.json"
        return json.loads(path.read_text()) if path.exists() else None

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_vote_before_its_bill_is_folded_in_when_the_bill_comes(self):
        # Night 1: a vote for "SJRes 999" and no bill, so a placeholder folder.
        self.night(bill("HB69"), votes=[self.vote("SJRes 999")])
        self.assertEqual(self.folders(), ["HB69", "SJRes999"])
        self.assertEqual(list(self.tracking()), ["SJRes999"])
        # Night 2: the bill comes, spelled "SJRES 999", and the vote again. One log,
        # with the vote's first_seen from night 1; the placeholder folder is gone and
        # no longer tracked as an orphan.
        out = self.night(bill("HB69"), bill("SJRES 999"), votes=[self.vote("SJRes 999")])
        self.assertEqual(self.folders(), ["HB69", "SJRES999"])
        [line] = self.votes("SJRES999")
        self.assertEqual(line["first_seen"], NIGHTS[0])
        self.assertEqual(self.tracking(), {})
        self.assertIn("Folded SJRes999 into SJRES999", out)
        # Night 3: nothing changes.
        before = self.snapshot()
        self.night(bill("HB69"), bill("SJRES 999"), votes=[self.vote("SJRes 999")])
        self.assertEqual(self.snapshot(), before)

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_vote_only_the_placeholder_has_is_moved_with_its_first_seen(self):
        self.night(bill("HB69"), votes=[self.vote("SJRes 999")])
        ghost_line = self.votes("SJRes999")[0]
        self.night(bill("HB69"), bill("SJRES 999"))  # the vote isn't in tonight's scrape
        self.assertEqual(self.folders(), ["HB69", "SJRES999"])
        self.assertEqual(self.votes("SJRES999"), [ghost_line])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_vote_that_changed_tonight_keeps_tonights_version(self):
        self.night(bill("HB69"), votes=[self.vote("SJRes 999", yes=36)])
        self.night(bill("HB69"), bill("SJRES 999"), votes=[self.vote("SJRes 999", yes=37)])
        [line] = self.votes("SJRES999")
        self.assertEqual(line["vote_event"]["counts"], [{"option": "yes", "value": 37}])
        self.assertEqual(line["first_seen"], NIGHTS[1])  # a correction is news
        self.assertEqual(self.folders(), ["HB69", "SJRES999"])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_newer_version_in_the_placeholder_is_appended_as_a_correction(self):
        # The bill's spelling had the vote first; later nights put a corrected version
        # in a placeholder folder (usa-119 before this fix).
        self.night(bill("SJRES 999"), votes=[self.vote("SJRES 999", yes=36)])
        [old] = self.votes("SJRES999")
        ghost = self.bill_dir("SJRes999")
        ghost.mkdir()
        (ghost / "placeholder.json").write_text(json.dumps({"identifier": "SJRes 999", "placeholder": True}))
        newer = {**old, "id": "x", "first_seen": NIGHTS[1],
                 "vote_event": {**old["vote_event"], "counts": [{"option": "yes", "value": 37}]}}
        (ghost / "vote_event_logs.jsonl").write_text(json.dumps(newer) + "\n")
        self.night(bill("SJRES 999"))
        lines = self.votes("SJRES999")
        self.assertEqual(lines[0], old)
        self.assertEqual(lines[1], {**newer, "id": old["id"]})
        self.assertEqual(self.folders(), ["SJRES999"])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_line_break_character_in_a_vote_is_not_a_new_line(self):
        # U+2028, U+2029 and U+0085 are written as they are, and str.splitlines() splits
        # on them: the night the bill came, the format stopped, and again every night.
        for n, char in enumerate("\u2028\u2029\u0085"):
            vote = {**self.vote(f"SJRes {n}"), "motion_text": f"On the Motion{char}to Proceed"}
            self.night(bill("HB69"), votes=[vote])
            [ghost] = self.votes(f"SJRes{n}")
            self.night(bill("HB69"), bill(f"SJRES {n}"), votes=[vote])
            [line] = self.votes(f"SJRES{n}")
            self.assertEqual(line["first_seen"], ghost["first_seen"])
            self.assertEqual(line["vote_event"]["motion_text"], vote["motion_text"])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_vote_corrected_in_the_placeholder_keeps_one_id(self):
        # Logged on night 1, corrected on night 2; the bill comes on night 3 without it.
        self.night(bill("HB69"), votes=[self.vote("SJRes 999", yes=36)])
        self.night(bill("HB69"), votes=[self.vote("SJRes 999", yes=37)])
        ghost_lines = self.votes("SJRes999")
        self.assertEqual(len({line["id"] for line in ghost_lines}), 1)
        self.assertEqual(len(ghost_lines), 2)
        self.night(bill("HB69"), bill("SJRES 999"))
        self.assertEqual(self.votes("SJRES999"), ghost_lines)

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_corrected_vote_whose_id_the_bill_uses_gets_one_new_id(self):
        # The id is the vote's time and result, so another vote of the bill can have it.
        self.night(bill("HB69"), votes=[self.vote("SJRes 999", yes=36)])
        self.night(bill("HB69"), votes=[self.vote("SJRes 999", yes=37)])
        ghost_id = self.votes("SJRes999")[0]["id"]
        other = {**self.vote("SJRES 999", identifier="us-2026-upper-300", yes=50), "motion_text": "On Passage"}
        self.night(bill("HB69"), bill("SJRES 999"), votes=[other])
        lines = self.votes("SJRES999")
        self.assertEqual([line["vote_event"]["counts"][0]["value"] for line in lines], [50, 36, 37])
        self.assertEqual(lines[0]["id"], ghost_id)
        self.assertEqual(lines[1]["id"], lines[2]["id"])
        self.assertNotEqual(lines[1]["id"], ghost_id)

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_placeholder_with_other_files_is_left(self):
        self.night(bill("HB69"), votes=[self.vote("SJRes 999")])
        (self.bill_dir("SJRes999") / "notes.txt").write_text("?")
        out = self.night(bill("HB69"), bill("SJRES 999"), votes=[self.vote("SJRes 999")])
        self.assertEqual(self.folders(), ["HB69", "SJRES999", "SJRes999"])
        self.assertIn("SJRes999 matches SJRES999 but holds other files", out)
        self.assertEqual(list(self.tracking()), ["SJRes999"])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_an_ambiguous_placeholder_stays_an_orphan(self):
        self.night(bill("HB 1"), bill("Hb 1"), votes=[self.vote("hB 1", identifier="ga-1")])
        self.night(bill("HB 1"), bill("Hb 1"))
        self.assertEqual(self.folders(), ["HB1", "Hb1", "hB1"])
        self.assertEqual(self.tracking()["hB1"]["occurrence_count"], 2)


class VotesThatArentTheBills(Nights):
    """A vote dated before its session's start and before its bill's first action (or
    the bill has none) isn't the bill's (utils/set_aside.py): IA's votes scraper read
    the 2026 journals and filed 746 votes under 2027-2028. Such a vote goes to
    .windycivi/errors/placeholder_votes_set_aside.jsonl, not the bill's log, on all
    three routes: filed tonight, a bill taking a placeholder folder, a fold."""

    jurisdiction = {"legislative_sessions": [{"identifier": "2026", "start_date": "2026-01-12"}]}
    WRONG = "2025-02-10T05:00:00+00:00"  # a vote of the session before
    RIGHT = "2026-01-20T15:00:00+00:00"

    def vote(self, bill_identifier="HB 69", identifier="ga-1", start=RIGHT, yes=36):
        return {"identifier": identifier, "motion_text": "Shall the bill pass?", "start_date": start,
                "result": "pass", "organization": UPPER, "legislative_session": "2026",
                "bill_identifier": bill_identifier, "counts": [{"option": "yes", "value": yes}], "votes": [],
                "dedupe_key": f"https://x/{identifier}"}

    def log_path(self, identifier="HB69"):
        return self.bill_dir(identifier) / "vote_event_logs.jsonl"

    def votes(self, identifier="HB69"):
        path = self.log_path(identifier)
        return [json.loads(l) for l in path.read_text(encoding="utf-8").split("\n") if l] if path.exists() else []

    def aside(self):
        path = self.errors / SET_ASIDE_FILE
        return [json.loads(l) for l in path.read_text(encoding="utf-8").split("\n") if l] if path.exists() else []

    # Filed tonight

    def test_a_vote_of_another_session_is_set_aside_not_filed(self):
        self.night(bill())
        out = self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.assertEqual(self.votes(), [])
        [row] = self.aside()
        self.assertEqual(
            {k: v for k, v in row.items() if k != "line"},
            {"bill": "country:us/state:ga/sessions/2026/bills/HB69", "route": "filed",
             "reason": "before_session_and_first_action", "vote_date": "2025-02-10",
             "session_start": "2026-01-12", "first_action": "2026-01-14", "night": NIGHTS[1]})
        line = json.loads(row["line"])
        self.assertEqual((line["first_seen"], line["vote_event"]["start_date"]), (NIGHTS[1], self.WRONG))
        self.assertEqual(row["line"], L.dumps(line))  # the line the log would have had
        self.assertIn("HB69: 1 vote line(s) from tonight's scrape set aside", out)
        # Sent again every night, as IA's were: recorded once.
        before = self.snapshot()
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.assertEqual(self.snapshot(), before)

    def test_two_copies_in_one_scrape_are_recorded_once(self):
        self.night(bill(), votes=[self.vote(start=self.WRONG), self.vote(start=self.WRONG)])
        self.assertEqual(len(self.aside()), 1)

    def test_a_cut_off_line_in_the_file_never_stops_the_night(self):
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        path = self.errors / SET_ASIDE_FILE
        path.write_bytes(path.read_bytes() + b'{"bill": "country:us/sta')  # an interrupted write
        out = self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.assertIn(f"{SET_ASIDE_FILE} line 2 doesn't read; skipped", out)
        raw = path.read_bytes().split(b"\n")
        self.assertEqual(raw[1], b'{"bill": "country:us/sta')  # left as it is
        self.assertEqual(self.votes(), [])

    def test_no_run_stamp_no_check(self):
        lines = [L.vote_event_line(self.vote(start=self.WRONG), None)]
        self.assertIs(A.filter_filed(self.repo, self.bill_dir(), lines, {"2026": "2026-01-12"}, None, L._find_vote),
                      lines)

    def test_a_corrected_version_of_a_vote_set_aside_is_recorded_once_more(self):
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.night(bill(), votes=[self.vote(start=self.WRONG, yes=37)])
        self.night(bill(), votes=[self.vote(start=self.WRONG, yes=37)])
        self.assertEqual([json.loads(r["line"])["vote_event"]["counts"][0]["value"] for r in self.aside()], [36, 37])
        self.assertEqual(self.votes(), [])

    def test_votes_that_fit_the_session_or_the_bill_are_filed_as_before(self):
        # Inside the session; and before it but on a bill prefiled earlier (NH's
        # organisation day, FL's committee weeks): both the bill's.
        prefiled = bill("HB 70", actions=[action("Prefiled", date="2025-12-01")])
        self.night(bill(), prefiled, votes=[
            self.vote(), self.vote("HB 70", identifier="ga-2", start="2026-01-07T15:00:00+00:00")])
        self.assertEqual(len(self.votes()), 1)
        self.assertEqual(len(self.votes("HB70")), 1)
        self.assertEqual(self.aside(), [])

    def test_the_days_themselves_are_the_bills(self):
        # HI's opening-day votes: on the day of the bill's first action, before the
        # listed start. And a vote on the session's first day, before the bill's first action.
        self.night(bill(actions=[action("Introduced", date="2026-01-08")]),
                   bill("HB 70", actions=[action("Introduced", date="2026-01-14")]),
                   votes=[self.vote(start="2026-01-08T15:00:00+00:00"),
                          self.vote("HB 70", identifier="ga-2", start="2026-01-12T15:00:00+00:00")])
        self.assertEqual((len(self.votes()), len(self.votes("HB70"))), (1, 1))
        self.assertEqual(self.aside(), [])

    def test_a_bill_with_no_actions(self):
        self.night(bill(actions=[]), votes=[self.vote(start=self.WRONG)])
        [row] = self.aside()
        self.assertEqual((row["reason"], row["first_action"]), ("before_session_no_actions", None))

    def test_one_vote_of_the_day_before_the_first_action_but_in_the_session_is_filed(self):
        # NY's rules votes a day before the bill's first action: inside the session.
        self.night(bill(actions=[action("Introduced", date="2026-01-21")]), votes=[self.vote()])
        self.assertEqual(len(self.votes()), 1)

    def test_a_vote_set_aside_is_filed_once_its_bill_gains_an_earlier_action(self):
        # The check uses what the bill has when the vote is filed.
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.assertEqual(len(self.aside()), 1)
        earlier = bill(actions=[action("Prefiled", date="2025-01-10"), action("Introduced", cls=["introduction"])])
        self.night(earlier, votes=[self.vote(start=self.WRONG)])
        [line] = self.votes()
        self.assertEqual(line["first_seen"], NIGHTS[1])  # filed as new that night
        self.assertEqual(len(self.aside()), 1)  # the record stays

    def test_a_vote_the_log_already_has_is_left_to_the_log_rules(self):
        # Votes logged before this check existed stay, byte for byte.
        self.jurisdiction = None
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        before = self.log_path().read_bytes()
        self.jurisdiction = VotesThatArentTheBills.jurisdiction
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        self.assertEqual(self.log_path().read_bytes(), before)
        self.assertEqual(self.aside(), [])

    def test_a_session_with_no_start_date_sets_nothing_aside_and_says_so_once(self):
        self.jurisdiction = {"legislative_sessions": [{"identifier": "2026", "start_date": ""}]}
        self.night(bill("HB 70"), votes=[self.vote("HB 70", start=self.WRONG)])  # a placeholder
        out = self.night(bill(), bill("HB 70"), bill("HB 71"), votes=[
            self.vote(start=self.WRONG), self.vote("HB 71", identifier="ga-3", start=self.WRONG),
            self.vote("HB 70", start=self.WRONG)])
        self.assertEqual(out.count("Session 2026 has no start date"), 1)
        self.assertEqual((len(self.votes()), len(self.votes("HB71")), len(self.votes("HB70"))), (1, 1, 1))
        self.assertEqual(self.aside(), [])

    def test_no_jurisdiction_file_sets_nothing_aside(self):
        self.jurisdiction = None
        out = self.night(bill(), bill("HB 70"), votes=[
            self.vote(start=self.WRONG), self.vote("HB 70", identifier="ga-2", start=self.WRONG)])
        self.assertEqual((len(self.votes()), len(self.votes("HB70"))), (1, 1))
        self.assertEqual(out.count("The scrape has no jurisdiction file"), 1)
        self.assertNotIn("has no start date", out)

    def test_a_vote_with_no_date_stays_the_bills(self):
        self.night(bill(actions=[]), votes=[self.vote(start=None), self.vote(identifier="ga-2", start="soon")])
        self.assertEqual(len(self.votes()), 2)
        self.assertEqual(self.aside(), [])

    def test_actions_with_no_dates(self):
        self.night(bill(actions=[action("Introduced", date="")]), votes=[self.vote(start=self.WRONG)])
        [row] = self.aside()
        self.assertEqual((row["reason"], row["first_action"]), ("before_session_no_action_dates", None))

    def test_session_starts(self):
        scrape = self.root / "s"
        scrape.mkdir()
        self.assertEqual(session_starts(scrape), {})
        (scrape / "jurisdiction_x.json").write_text(json.dumps({"legislative_sessions": [
            {"identifier": "2026", "start_date": "2026-01-12"}, {"identifier": "2027"},
            {"identifier": "2028", "start_date": "2028-01-10T00:00:00"}]}))
        self.assertEqual(session_starts(scrape), {"2026": "2026-01-12", "2028": "2028-01-10"})

    # A bill takes its placeholder folder

    def test_votes_that_came_first_stay_when_their_bill_comes(self):
        self.night(bill("HB 1"), votes=[self.vote()])  # no HB 69 yet: a placeholder
        self.assertTrue((self.bill_dir() / "placeholder.json").exists())
        before = self.log_path().read_bytes()
        self.night(bill("HB 1"), bill(), votes=[self.vote()])
        self.assertFalse((self.bill_dir() / "placeholder.json").exists())
        self.assertEqual(self.log_path().read_bytes(), before)
        self.assertEqual(self.aside(), [])

    def test_another_bills_votes_are_set_aside_when_the_bill_comes(self):
        wrong = self.vote(identifier="ga-9", start=self.WRONG)
        self.night(bill("HB 1"), votes=[self.vote(), wrong])
        raw = self.log_path().read_bytes().splitlines(keepends=True)
        [wrong_at] = [i for i, r in enumerate(raw) if b"ga-9" in r]
        out = self.night(bill("HB 1"), bill(), votes=[self.vote(), wrong])
        self.assertEqual(self.log_path().read_bytes(), b"".join(r for i, r in enumerate(raw) if i != wrong_at))
        [row] = self.aside()
        self.assertEqual((row["route"], row["reason"], row["night"]),
                         ("took_placeholder", "before_session_and_first_action", NIGHTS[1]))
        self.assertNotIn("from", row)
        self.assertEqual(row["line"].encode("utf-8") + b"\n", raw[wrong_at])  # byte for byte
        self.assertIn("HB69: 1 vote line(s) in the placeholder folder it took set aside", out)
        self.assertIn("Vote lines set aside, not their bill's: 1", out)
        # The scraper keeps sending it (IA): it stays out, recorded once.
        before = self.snapshot()
        self.night(bill("HB 1"), bill(), votes=[self.vote(), wrong])
        self.assertEqual(self.snapshot(), before)

    def test_a_line_is_kept_byte_for_byte(self):
        self.night(bill("HB 1"), votes=[self.vote(start=self.WRONG)])
        path = self.log_path()
        odd = path.read_bytes().rstrip(b"\n") + b"  \n"  # a line as no writer of ours writes it
        path.write_bytes(odd)
        self.night(bill("HB 1"), bill())
        [row] = self.aside()
        self.assertEqual(row["line"].encode("utf-8") + b"\n", odd)

    def test_a_correction_on_the_night_the_bill_comes_is_set_aside_too(self):
        # That night tonight's scrape is filed against the placeholder's log, so a
        # changed version of another bill's vote is logged as its correction.
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG)])
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertFalse(self.log_path().exists())
        self.assertEqual([(r["route"], json.loads(r["line"])["vote_event"]["counts"][0]["value"]) for r in self.aside()],
                         [("took_placeholder", 36), ("took_placeholder", 40)])
        before = self.snapshot()
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertEqual(self.snapshot(), before)

    def test_a_vote_that_flips_back_stays_in_one_place(self):
        # Wrong, then right (the bill's), then wrong again the night the bill comes:
        # its last earlier line stays, so tonight's correction stays with it. Not in
        # the log and the file both.
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG)])
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", yes=37)])
        out = self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertEqual([l["vote_event"]["counts"][0]["value"] for l in self.votes()], [37, 40])
        self.assertEqual([json.loads(r["line"])["vote_event"]["counts"][0]["value"] for r in self.aside()], [36])
        self.assertIn("HB69: 1 vote line(s) in the placeholder folder it took set aside", out)
        before = self.snapshot()
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertEqual(self.snapshot(), before)

    def test_the_run_summary_doesnt_count_votes_set_aside_as_saved(self):
        self.night(bill())
        with contextlib.redirect_stdout(io.StringIO()):
            ts = read_latest_timestamps(self.repo)
            scrape = self.root / "s"
            scrape.mkdir()
            (scrape / "jurisdiction_x.json").write_text(json.dumps(self.jurisdiction))
            (scrape / "bill_0.json").write_text(json.dumps(bill()))
            for n, v in enumerate([self.vote(start=self.WRONG), self.vote(identifier="ga-2")]):
                (scrape / f"vote_event_{n}.json").write_text(json.dumps(v))
            files = load_json_files(scrape, self.errors / "event_archive", self.errors, ts)
            counts = process_and_save(
                "ga", files, self.errors, {"2026": {"name": "2026", "date_folder": "2026-2026"}},
                self.repo / ".windycivi" / "new_sessions_added.txt", self.repo, ts, self.repo,
                first_seen=NIGHTS[1])
        self.assertEqual((counts["votes"], counts["votes_set_aside"]), (1, 1))
        self.assertEqual(len(self.aside()), 1)

    def test_the_run_summary_says_how_many_were_set_aside(self):
        # main.py itself: filed tonight, and taken out of a placeholder log.
        from click.testing import CliRunner
        import main as M

        def run(n, *bills, votes=()):
            scrape = self.root / f"main{n}"
            scrape.mkdir()
            (scrape / "jurisdiction_x.json").write_text(json.dumps({"legislative_sessions": [
                {"identifier": "2026", "name": "2026", "start_date": "2026-01-12", "end_date": "2026-12-31"}]}))
            for i, b in enumerate(bills):
                (scrape / f"bill_{i}.json").write_text(json.dumps(b))
            for i, v in enumerate(votes):
                (scrape / f"vote_event_{i}.json").write_text(json.dumps(v))
            r = CliRunner().invoke(M.main, ["--state", "ga", "--openstates-data-folder", str(scrape),
                                           "--git-repo-folder", str(self.repo), "--first-seen", NIGHTS[n]])
            self.assertEqual(r.exit_code, 0, r.output)
            return r.output

        quiet = run(0, bill(), votes=[self.vote()])
        self.assertNotIn("Votes set aside", quiet)
        run(1, bill(), votes=[self.vote("HB 70", identifier="ga-9", start=self.WRONG)])  # a placeholder
        out = run(2, bill(), bill("HB 70"), votes=[self.vote(identifier="ga-8", start=self.WRONG)])
        self.assertIn("Votes set aside: 2 (not their bill's;", out)  # 1 filed + 1 from the placeholder

    def test_right_then_wrong_then_wrong_stays_in_one_place(self):
        # The mirror of the flip back: an earlier line stays (the bill's), so
        # tonight's correction stays with it.
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9")])
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=37)])
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertEqual([l["vote_event"]["counts"][0]["value"] for l in self.votes()], [36, 40])
        self.assertEqual([json.loads(r["line"])["vote_event"]["counts"][0]["value"] for r in self.aside()], [37])
        before = self.snapshot()
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=40)])
        self.assertEqual(self.snapshot(), before)

    def test_a_version_the_placeholder_went_back_to_is_recorded_once(self):
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG)])
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG, yes=37)])
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG)])
        self.assertEqual(len(self.votes()), 3)
        self.night(bill("HB 1"), bill())
        self.assertFalse(self.log_path().exists())
        self.assertEqual([json.loads(r["line"])["vote_event"]["counts"][0]["value"] for r in self.aside()], [36, 37])

    def test_a_take_over_doesnt_record_a_vote_twice(self):
        # Built by hand (no night leads here today): the vote is already recorded for
        # the bill, and a placeholder log holds it when the bill comes.
        self.night(bill(), votes=[self.vote(start=self.WRONG)])
        [row] = self.aside()
        (self.bill_dir() / "metadata.json").unlink()
        (self.bill_dir() / "placeholder.json").write_text(json.dumps({"identifier": "HB 69", "placeholder": True}))
        self.log_path().write_text(row["line"] + "\n", encoding="utf-8")
        self.night(bill())
        self.assertEqual(len(self.aside()), 1)
        self.assertFalse(self.log_path().exists())

    def test_a_correction_into_the_session_on_that_night_stays(self):
        # The correction moves the vote into the session: it's the bill's now.
        self.night(bill("HB 1"), votes=[self.vote(identifier="ga-9", start=self.WRONG)])
        self.night(bill("HB 1"), bill(), votes=[self.vote(identifier="ga-9")])
        [line] = self.votes()
        self.assertEqual((line["first_seen"], line["vote_event"]["start_date"]), (NIGHTS[1], self.RIGHT))
        self.assertEqual([r["route"] for r in self.aside()], ["took_placeholder"])

    def test_a_log_left_empty_is_removed(self):
        self.night(bill("HB 1"), votes=[self.vote(start=self.WRONG)])
        self.night(bill("HB 1"), bill())
        self.assertFalse(self.log_path().exists())
        self.assertEqual([r["route"] for r in self.aside()], ["took_placeholder"])

    def test_tonights_lines_are_never_set_aside_as_earlier_ones(self):
        meta = self.root / "metadata.json"
        meta.write_text(json.dumps({"actions": [{"date": "2026-01-14"}]}))
        lines = [{"id": "a", "first_seen": NIGHTS[0], "vote_event": {"start_date": self.WRONG}},
                 {"id": "b", "first_seen": NIGHTS[1], "vote_event": {"start_date": self.WRONG}},
                 {"id": "a", "first_seen": NIGHTS[1], "vote_event": {"start_date": self.WRONG}},
                 {"first_seen": NIGHTS[1], "vote_event": {"start_date": self.WRONG}}]
        # b is tonight's own, filed (and checked) tonight; a's second line is tonight's correction of a.
        self.assertEqual(list(A.earlier_lines_to_set_aside(lines, meta, "2026-01-12", NIGHTS[1])), [0, 2])
        self.assertEqual(A.earlier_lines_to_set_aside(lines, meta, "2026-01-12", None), {})
        self.assertEqual(A.earlier_lines_to_set_aside(lines, meta, None, NIGHTS[1]), {})

    # A placeholder folds into the bill spelled differently

    def ghost(self, lines, name="SJRes999"):
        ghost = self.bill_dir(name)
        ghost.mkdir(parents=True)
        (ghost / "placeholder.json").write_text(json.dumps({"identifier": name, "placeholder": True}))
        (ghost / "vote_event_logs.jsonl").write_bytes(b"".join((L.dumps(l) + "\n").encode() for l in lines))
        return ghost

    def real(self, name="SJRES999X"):
        real = self.bill_dir(name)
        real.mkdir(parents=True)
        (real / "metadata.json").write_text(json.dumps({"actions": [{"date": "2026-01-14"}]}))
        return real

    def test_a_fold_sets_aside_another_bills_vote_and_folds_the_rest(self):
        # fold_into_bill itself, so it runs on any disk (the fold through whole
        # nights needs one where case matters: test_a_fold_through_whole_nights).
        from postprocessors.cleanup_placeholders import fold_into_bill
        right = L.vote_event_line(self.vote("SJRes 999"), NIGHTS[0])
        wrong = L.vote_event_line(self.vote("SJRes 999", identifier="ga-9", start=self.WRONG), NIGHTS[0])
        ghost, real = self.ghost([right, wrong]), self.real()
        raw = (ghost / "vote_event_logs.jsonl").read_bytes().splitlines(keepends=True)
        with contextlib.redirect_stdout(io.StringIO()):
            stats = fold_into_bill(ghost, real, NIGHTS[1], self.repo, "2026-01-12")
        self.assertEqual((stats["votes_moved"], stats["set_aside"]), (1, 1))
        self.assertEqual([l["vote_event"]["identifier"] for l in self.votes("SJRES999X")], ["ga-1"])
        [row] = self.aside()
        self.assertEqual((row["route"], row["from"], row["line"].encode() + b"\n"),
                         ("folded", "country:us/state:ga/sessions/2026/bills/SJRes999", raw[1]))
        self.assertFalse(ghost.exists())

    def test_a_vote_filed_and_folded_on_one_night_is_recorded_once(self):
        from handlers.vote_event import file_votes
        from postprocessors.cleanup_placeholders import fold_into_bill
        wrong = self.vote("SJRes 999", identifier="ga-9", start=self.WRONG)
        ghost, real = self.ghost([L.vote_event_line(dict(wrong), NIGHTS[0])]), self.real()
        with contextlib.redirect_stdout(io.StringIO()):
            file_votes({real: [L.vote_event_line(dict(wrong), NIGHTS[1])]}, "ga", starts={"2026": "2026-01-12"},
                       repo_root=self.repo, first_seen=NIGHTS[1])
            stats = fold_into_bill(ghost, real, NIGHTS[1], self.repo, "2026-01-12")
        self.assertEqual([r["route"] for r in self.aside()], ["filed"])
        self.assertEqual((stats["set_aside"], self.votes("SJRES999X")), (1, []))
        self.assertFalse(ghost.exists())

    def test_a_fold_records_a_version_the_placeholder_went_back_to_once(self):
        from postprocessors.cleanup_placeholders import fold_into_bill
        lines = [L.vote_event_line(self.vote("SJRes 999", identifier="ga-9", start=self.WRONG, yes=yes), night)
                 for yes, night in ((36, NIGHTS[0]), (37, NIGHTS[1]), (36, NIGHTS[2]))]
        ghost, real = self.ghost(lines), self.real()
        with contextlib.redirect_stdout(io.StringIO()):
            stats = fold_into_bill(ghost, real, NIGHTS[3], self.repo, "2026-01-12")
        self.assertEqual((stats["votes_moved"], stats["set_aside"]), (0, 3))
        rows = self.aside()
        self.assertEqual([json.loads(r["line"])["vote_event"]["counts"][0]["value"] for r in rows], [36, 37])
        self.assertEqual({(r["route"], r["from"]) for r in rows},
                         {("folded", "country:us/state:ga/sessions/2026/bills/SJRes999")})
        self.assertEqual(self.votes("SJRES999X"), [])
        self.assertFalse(ghost.exists())

    def test_a_fold_of_votes_that_came_first_is_as_before(self):
        from postprocessors.cleanup_placeholders import fold_into_bill
        lines = [L.vote_event_line(self.vote("SJRes 999", identifier=f"ga-{n}"), NIGHTS[0]) for n in (1, 2)]
        results = []
        for start in ("2026-01-12", None):  # the check, and none
            with contextlib.redirect_stdout(io.StringIO()):
                fold_into_bill(self.ghost(lines), self.real(), NIGHTS[1], self.repo, start)
            results.append((self.log_path("SJRES999X").read_bytes(), self.aside()))
            for f in (self.bill_dir("SJRES999X"),):
                for p in f.iterdir():
                    p.unlink()
                f.rmdir()
        self.assertEqual(results[0], results[1])
        self.assertEqual(results[0][1], [])

    def test_the_cleanup_checks_a_fold(self):
        # The cleanup's fold route on any disk: the placeholder folder's match is
        # given (BillFolders.resolve), here to a bill named HB69X.
        from utils.path_utils import BillFolders
        self.night(bill("HB 1"), votes=[self.vote(), self.vote(identifier="ga-9", start=self.WRONG)])
        real = self.real("HB69X")
        ghost = self.bill_dir()
        with mock.patch.object(BillFolders, "resolve", lambda self, folder: (real, None) if folder == ghost
                               else (folder, None)):
            self.night(bill("HB 1"))
        self.assertEqual([l["vote_event"]["identifier"] for l in self.votes("HB69X")], ["ga-1"])
        self.assertEqual([(r["route"], r["from"]) for r in self.aside()],
                         [("folded", "country:us/state:ga/sessions/2026/bills/HB69")])

    @unittest.skipUnless(CASE_SENSITIVE, "needs a disk where case matters")
    def test_a_fold_through_whole_nights(self):
        self.night(bill("HB 1"), votes=[self.vote("SJRes 999"), self.vote("SJRes 999", identifier="ga-9",
                                                                          start=self.WRONG)])
        out = self.night(bill("HB 1"), bill("SJRES 999"))
        self.assertEqual([l["vote_event"]["identifier"] for l in self.votes("SJRES999")], ["ga-1"])
        self.assertEqual([(r["route"], r["from"]) for r in self.aside()],
                         [("folded", "country:us/state:ga/sessions/2026/bills/SJRes999")])
        self.assertIn("SJRES999: 1 vote line(s) from its placeholder folder set aside", out)


if __name__ == "__main__":
    unittest.main()
