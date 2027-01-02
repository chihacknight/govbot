#!/usr/bin/env python3
"""Offline tests for utils/log_jsonl.py: the per-bill action/vote .jsonl logs.

    cd actions/format && python3 test_log_jsonl.py
"""

import copy
import json
import time
import os
import tempfile
import unittest
from pathlib import Path

from utils import log_jsonl as L

SEEN_1 = "2026-09-28T10:46:01+00:00"
SEEN_2 = "2026-09-29T10:33:32+00:00"
SOURCES = [{"url": "https://wyoleg.gov/Legislation/2025/SF0015", "note": ""}]


def action(desc, date="2025-01-14T21:05:15+00:00", cls=None, org='~{"classification": "upper"}'):
    return {"description": desc, "date": date, "classification": cls or [], "organization_id": org}


def vote(motion="SF0001S2001: Amendment adopted", counts=((("yes", 20), ("no", 11))), identifier="",
         start="2026-02-17T18:10:05+00:00", result="pass", rows=None, url="https://lso.wyoleg.gov/x", dedupe_key=None):
    extra = {"dedupe_key": dedupe_key} if dedupe_key else {}
    return {
        **extra,
        "identifier": identifier,
        "motion_text": motion,
        "motion_classification": [],
        "start_date": start,
        "result": result,
        "organization": '~{"classification": "upper"}',
        "legislative_session": "2026",
        "bill": "e53afd06-bbfa-11f1-ad59-beabf7e4c37f",
        "bill_action": None,
        "bill_identifier": "SF0001",
        "votes": rows if rows is not None else [
            {"option": "yes", "voter_name": "Anderson", "voter_id": '~{"name": "Anderson"}', "note": ""},
            {"option": "no", "voter_name": "Baker", "voter_id": '~{"name": "Baker"}', "note": ""},
        ],
        "counts": [{"option": o, "value": v} for o, v in counts],
        "sources": [{"url": url, "note": ""}],
        "extras": {},
    }


def lines(path):
    return [json.loads(l) for l in Path(path).read_text(encoding="utf-8").splitlines() if l.strip()]


class Tmp(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.bill = Path(self._tmp.name) / "bill"
        self.bill.mkdir()

    def tearDown(self):
        self._tmp.cleanup()

    def add_actions(self, actions, seen=SEEN_1):
        return L.append_actions(self.bill, [L.action_line(a, "SF0015", SOURCES, "2025", seen) for a in actions])

    def add_votes(self, votes, seen=SEEN_1, state=None):
        return L.append_votes(self.bill, [L.vote_event_line(v, seen) for v in votes], state)

    def last_vote(self):
        return lines(self.bill / L.VOTE_EVENT_LOG_FILE)[-1]["vote_event"]


class ActionLogTests(Tmp):
    def test_line_shape(self):
        self.add_actions([action("Introduced", cls=["introduction"])])
        [line] = lines(self.bill / L.ACTION_LOG_FILE)
        self.assertEqual(list(line), ["id", "first_seen", "chamber", "action", "bill_id"])
        self.assertEqual(line["id"], "20250114T210515Z.classification.introduction.upper")
        self.assertEqual(line["first_seen"], SEEN_1)
        self.assertEqual(line["chamber"], "upper")
        self.assertEqual(line["action"]["occurred_at"], "2025-01-14T21:05:15+00:00")
        self.assertEqual(line["action"]["sources"], SOURCES)  # kept on purpose: a lone line leads back to the bill
        self.assertEqual(line["bill_id"], "SF0015")

    def test_rerun_adds_nothing(self):
        self.assertEqual(self.add_actions([action("A"), action("B", date="2025-01-15")]), 2)
        before = (self.bill / L.ACTION_LOG_FILE).read_bytes()
        self.assertEqual(self.add_actions([action("A"), action("B", date="2025-01-15")], seen=SEEN_2), 0)
        self.assertEqual((self.bill / L.ACTION_LOG_FILE).read_bytes(), before)

    def test_append_only_in_first_seen_order(self):
        # A late-posted action dated BEFORE existing ones still goes at the end:
        # the file's order is the order we saw things, so git diff = only new lines.
        self.add_actions([action("Later", date="2025-03-01")])
        self.add_actions([action("Backdated", date="2025-01-01")], seen=SEEN_2)
        got = lines(self.bill / L.ACTION_LOG_FILE)
        self.assertEqual([l["action"]["description"] for l in got], ["Later", "Backdated"])
        self.assertEqual([l["first_seen"] for l in got], [SEEN_1, SEEN_2])

    def test_whitespace_only_difference_is_the_same_action(self):
        # KY's 2026-09-29 scrape started emitting line breaks inside descriptions.
        self.add_actions([action("reported favorably, 1st reading, to Calendar with Committee Substitute (1)")])
        added = self.add_actions(
            [action("reported favorably, 1st reading, to Calendar with Committee\r\n                    Substitute (1)")],
            seen=SEEN_2,
        )
        self.assertEqual(added, 0)

    def test_same_action_in_two_chambers_is_two_actions(self):
        self.add_actions([action("Read first time"), action("Read first time", org='~{"classification": "lower"}')])
        self.assertEqual(len(lines(self.bill / L.ACTION_LOG_FILE)), 2)

    def test_colliding_old_style_ids_get_a_suffix(self):
        # Same second + same slug used to overwrite one file with the other.
        self.add_actions([action("Read first time"), action("Read first time", org='~{"classification": "lower"}')])
        ids = [l["id"] for l in lines(self.bill / L.ACTION_LOG_FILE)]
        self.assertEqual(ids[0], "20250114T210515Z_read_first_time")
        self.assertTrue(ids[1].startswith("20250114T210515Z_read_first_time~"))
        self.assertEqual(len(set(ids)), 2)

    def test_interrupted_write_is_not_glued_to_the_next_line(self):
        self.add_actions([action("A")])
        path = self.bill / L.ACTION_LOG_FILE
        path.write_text(path.read_text().rstrip("\n"))  # lost the final newline
        self.add_actions([action("B", date="2025-02-01")])
        self.assertEqual(len(lines(path)), 2)

    def test_damaged_line_stops_the_run(self):
        (self.bill / L.ACTION_LOG_FILE).write_text('{"id": "x"\n')
        with self.assertRaises(ValueError):
            self.add_actions([action("A")])


class RewordingTests(Tmp):
    LOWER = '~{"classification": "lower"}'

    def a(self, desc, date="2025-02-26T15:00:00+00:00"):
        return action(desc, date=date, org=self.LOWER)

    def test_mt_first_reading_is_a_correction_not_a_new_action(self):
        # MT 2026-08-10: "(H) First Reading" -> "(H) 1st Reading" on every past bill.
        before = [self.a("(H) Introduced", "2025-02-25T15:00:00+00:00"), self.a("(H) First Reading")]
        after = [self.a("(H) Introduced", "2025-02-25T15:00:00+00:00"), self.a("(H) 1st Reading")]
        L.append_actions(self.bill, [L.action_line(x, "HB794", SOURCES, "2025", SEEN_1) for x in before])
        added = L.append_actions(self.bill, [L.action_line(x, "HB794", SOURCES, "2025", SEEN_2) for x in after],
                                 rewordings=L.find_rewordings(before, after))
        self.assertEqual(added, 1)
        got = lines(self.bill / L.ACTION_LOG_FILE)
        self.assertEqual([g["action"]["description"] for g in got], ["(H) Introduced", "(H) First Reading", "(H) 1st Reading"])
        self.assertEqual(got[1]["id"], got[2]["id"])  # same action, new wording
        # A later rewording of the rewording stays under the same id.
        again = [after[0], self.a("(H) 1st Reading (Floor)")]
        L.append_actions(self.bill, [L.action_line(x, "HB794", SOURCES, "2025", SEEN_2) for x in again],
                         rewordings=L.find_rewordings(after, again))
        self.assertEqual(lines(self.bill / L.ACTION_LOG_FILE)[3]["id"], got[1]["id"])

    def test_pairs_changed_actions_slot_by_slot(self):
        day = "2025-03-01"
        before = [self.a("A", day), self.a("B", day), self.a("C", day)]
        after = [self.a("A", day), self.a("B2", day), self.a("C2", day)]
        r = L.find_rewordings(before, after)
        self.assertEqual(r.pairs, {L.raw_action_key(after[1]): L.raw_action_key(before[1]),
                                   L.raw_action_key(after[2]): L.raw_action_key(before[2])})
        self.assertEqual(r.unpaired, 0)

    def test_different_count_on_the_date_is_not_paired(self):
        day = "2025-03-01"
        r = L.find_rewordings([self.a("Referred to Committee on Judiciary", day)],
                              [self.a("Referred to Senate Committee on Judiciary", day), self.a("Hearing", day)])
        self.assertEqual((r.pairs, r.unpaired), ({}, 2))

    def test_unchanged_actions_reordered_is_not_paired(self):
        day = "2025-03-01"
        r = L.find_rewordings([self.a("A", day), self.a("B", day), self.a("C", day)],
                              [self.a("B", day), self.a("A", day), self.a("C2", day)])
        self.assertEqual((r.pairs, r.unpaired), ({}, 1))

    def test_new_bill_and_new_date_have_nothing_to_reword(self):
        self.assertEqual(L.find_rewordings(None, [self.a("A")]).pairs, {})
        r = L.find_rewordings([self.a("A", "2025-03-01")], [self.a("A", "2025-03-01"), self.a("B", "2025-03-02")])
        self.assertEqual((r.pairs, r.unpaired), ({}, 0))  # a new date is just new


class VoteLogTests(Tmp):
    def test_rerun_adds_nothing(self):
        self.assertEqual(self.add_votes([vote()]), 1)
        self.assertEqual(self.add_votes([vote()], seen=SEEN_2), 0)

    def test_raw_duplicates_in_one_scrape_are_logged_once(self):
        # PA's scraper writes each vote ~5 times.
        self.assertEqual(self.add_votes([vote()] * 5), 1)

    def test_cosmetic_changes_are_not_corrections(self):
        self.add_votes([vote()])
        v = vote(url="http://LSO.wyoleg.gov/X", identifier="RCS#1413")  # URL format + roll-call number filled in later
        v["votes"] = list(reversed(v["votes"]))  # CA reorders voter rows
        v["bill"] = "another-scraper-uuid"
        v["bill_action"] = "(S) 3rd Reading Concurred"
        self.assertEqual(self.add_votes([v], seen=SEEN_2), 0)

    def test_correction_is_appended_under_the_same_id(self):
        self.add_votes([vote()])
        fixed = vote(identifier="RCS#7")
        fixed["votes"][1]["option"] = "yes"  # a member's vote corrected; counts stay the same
        self.assertEqual(self.add_votes([fixed], seen=SEEN_2), 1)
        first, second = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(first["id"], second["id"])
        self.assertEqual(second["first_seen"], SEEN_2)
        self.assertEqual(second["vote_event"]["votes"][1]["option"], "yes")

    def test_in_scrape_flip_flop_logs_once(self):
        # OH HB 14: each scrape holds the same 6-0 vote as both pass and fail.
        self.assertEqual(self.add_votes([vote(result="pass"), vote(result="fail")]), 1)
        for seen in (SEEN_2, "2026-09-30T10:00:00+00:00", "2026-10-01T10:00:00+00:00"):
            self.assertEqual(self.add_votes([vote(result="fail"), vote(result="pass")], seen=seen), 0)
        self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 1)

    def test_revert_is_logged_so_the_last_line_matches_the_scrape(self):
        # DE SB 315: pass -> fail -> pass. The reader shows the last line.
        self.add_votes([vote(result="pass")])
        self.assertEqual(self.add_votes([vote(result="fail")], seen=SEEN_2), 1)
        self.assertEqual(self.add_votes([vote(result="pass")], seen="2026-09-30T10:00:00+00:00"), 1)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual([v["vote_event"]["result"] for v in got], ["pass", "fail", "pass"])
        self.assertEqual(len({v["id"] for v in got}), 1)

    def test_two_new_versions_in_one_scrape_log_one_correction(self):
        self.add_votes([vote(result="pass")])
        self.assertEqual(self.add_votes([vote(result="fail"), vote(result="fail", counts=(("yes", 20), ("no", 11)), rows=[])], seen=SEEN_2), 1)
        self.assertEqual(self.last_vote()["result"], "fail")

    def test_nd_service_unavailable_night_logs_nothing(self):
        self.add_votes([vote()], state="nd")
        bad = vote(rows=[{"option": "yes", "voter_name": "Service Unavailable", "voter_id": "~{}", "note": ""},
                         {"option": "no", "voter_name": "Baker", "voter_id": "~{}", "note": ""}])
        self.assertEqual(self.add_votes([bad], seen=SEEN_2, state="nd"), 0)
        self.assertEqual(self.add_votes([vote()], seen="2026-09-30T10:00:00+00:00", state="nd"), 0)
        self.assertEqual(self.last_vote()["votes"][0]["voter_name"], "Anderson")
        # A new vote seen only on a bad night waits for a good one.
        self.assertEqual(self.add_votes([dict(bad, motion_text="Another motion")], seen=SEEN_2, state="nd"), 0)

    def test_nd_proxy_error_night_logs_nothing(self):
        self.add_votes([vote()], state="nd")
        bad = vote(rows=[{"option": "yes", "voter_name": "Proxy Error", "voter_id": "~{}", "note": ""}])
        self.assertEqual(self.add_votes([bad], seen=SEEN_2, state="nd"), 0)
        self.assertEqual(self.add_votes([vote()], seen="2026-09-30T10:00:00+00:00", state="nd"), 0)
        self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 1)

    def test_tn_empty_roll_call_logs_nothing(self):
        self.add_votes([vote()], state="tn")
        self.assertEqual(self.add_votes([vote(rows=[])], seen=SEEN_2, state="tn"), 0)
        self.assertEqual(self.add_votes([vote()], seen="2026-09-30T10:00:00+00:00", state="tn"), 0)
        self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 1)
        # A vote first seen with no voters is still logged: no earlier names to lose.
        self.assertEqual(self.add_votes([vote(motion="Another motion", rows=[])], seen=SEEN_2, state="tn"), 1)

    def test_change_to_an_empty_roll_call_is_logged_elsewhere(self):
        # OK HB 2374: ['STRIKE THE TITLE - ADOPTED'] -> [] is the scraper fixing its parsing.
        junk = [{"option": "yes", "voter_name": "STRIKE THE TITLE - ADOPTED", "voter_id": "~{}", "note": ""}]
        self.add_votes([vote(rows=junk)], state="ok")
        self.assertEqual(self.add_votes([vote(rows=[])], seen=SEEN_2, state="ok"), 1)
        self.assertEqual(self.last_vote()["votes"], [])

    def test_matching_roll_call_numbers_are_the_same_vote(self):
        self.add_votes([vote(identifier="RCS#9")])
        changed_counts = vote(identifier="RCS#9", counts=(("yes", 21), ("no", 10)))
        self.add_votes([changed_counts], seen=SEEN_2)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(len(got), 2)
        self.assertEqual(got[0]["id"], got[1]["id"])  # a correction, not a new vote

    def test_reused_identifier_on_different_votes_is_not_one_vote(self):
        # VA: the bill's document number on every procedural entry, same day.
        # MT: a committee vote and the later floor vote share one id.
        va = [vote(identifier="26200060D", motion=m, counts=(("yes", 0), ("no", 0)), result="fail")
              for m in ("Presented 26200060D", "Laid on Clerk's Desk")]
        mt = [vote(identifier="2025-SB 80-562", motion="do_pass", start="2025-01-30T22:29:58+00:00", counts=(("yes", 11), ("no", 0))),
              vote(identifier="2025-SB 80-562", motion="Do Pass", start="2025-02-04T20:21:02+00:00", counts=(("yes", 50), ("no", 0)))]
        self.assertEqual(self.add_votes(va + mt), 4)
        # Every later night: nothing, not a "correction" per entry.
        self.assertEqual(self.add_votes(va + mt, seen=SEEN_2), 0)
        self.assertEqual(len({l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)}), 4)

    def test_a_renamed_motion_is_a_correction_when_the_roll_call_document_matches(self):
        # IL HB 2146: the 2026-12-05 re-scrape named the committee motion "Do Pass", not "Executive".
        pdf = "https://ilga.gov/Documents/legislation/votehistory/104/house/committeevotes/10400HB2146_42108.pdf"
        self.add_votes([vote(motion="Executive", dedupe_key=pdf)])
        self.assertEqual(self.add_votes([vote(motion="Do Pass", dedupe_key=pdf)], seen=SEEN_2), 1)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(got[0]["id"], got[1]["id"])  # a correction, not a second vote
        self.assertEqual(self.last_vote()["motion_text"], "Do Pass")

    def test_two_roll_call_documents_are_two_votes_whatever_else_matches(self):
        # IL HB 4340: two committee roll calls on one day with the same counts.
        a = "https://ilga.gov/Documents/legislation/votehistory/104/senate/committeevotes/10400HB4340SCA5_47141.pdf"
        b = "https://ilga.gov/Documents/legislation/votehistory/104/senate/committeevotes/10400HB4340_47142.pdf"
        both = [vote(dedupe_key=a), vote(dedupe_key=b)]
        self.assertEqual(self.add_votes(both), 2)
        self.assertEqual(len({l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)}), 2)
        self.assertEqual(self.add_votes(both, seen=SEEN_2), 0)

    def test_a_re_keyed_copy_of_the_same_vote_is_the_same_vote(self):
        # NC moved its keys from "[H]-285" to the roll call transcript's URL, with a
        # correction (abstain became not voting).
        abstain = [{"option": "abstain", "voter_name": "Cairns", "voter_id": '~{"name": "Cairns"}', "note": ""}]
        self.add_votes([vote(dedupe_key="[H]-285", rows=abstain)])
        url = "https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/H/285"
        self.assertEqual(self.add_votes([vote(dedupe_key=url)], seen=SEEN_2), 1)
        self.assertEqual(len({l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)}), 1)

    def test_a_key_that_is_a_place_in_a_list_is_not_an_identity(self):
        # CA AB 1685: "#6" was one vote on 06-30 and another on 08-03, after the list moved.
        ca = "http://leginfo.legislature.ca.gov/faces/billVotesClient.xhtml?bill_id=202520260AB1685#6"
        self.add_votes([vote(motion="Set For Hearing [06-30-2026]", start="2026-06-30T07:00:00+00:00", dedupe_key=ca)])
        self.add_votes([vote(motion="Placed on suspense file", start="2026-08-03T07:00:00+00:00", dedupe_key=ca)], seen=SEEN_2)
        self.assertEqual(len({l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)}), 2)

    def test_a_corrected_time_on_the_same_day_is_a_correction(self):
        # Congress: Senate roll call 119-2 #182 moved from 09:40 to 21:40.
        self.add_votes([vote(identifier="us-2026-upper-182", start="2026-06-22T09:40:00+00:00")])
        self.assertEqual(self.add_votes([vote(identifier="us-2026-upper-182", start="2026-06-22T21:40:00+00:00")], seen=SEEN_2), 1)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(got[0]["id"], got[1]["id"])

    def test_read_votes_reads_each_roll_call_once_as_its_newest_version(self):
        il = "https://ilga.gov/Documents/legislation/votehistory/104/senate/committeevotes/10400HB4340_47142.pdf"
        il_2 = "https://ilga.gov/Documents/legislation/votehistory/104/senate/committeevotes/10400HB4340SCA5_47141.pdf"
        ca = "http://leginfo.legislature.ca.gov/faces/billVotesClient.xhtml?bill_id=202520260AB1685#6"
        line = lambda id_, **v: {"id": id_, "first_seen": SEEN_1, "chamber": "upper", "vote_event": {"motion_text": "m", "start_date": "2026-05-20", **v}}
        path = self.bill / L.VOTE_EVENT_LOG_FILE
        path.write_text("".join(json.dumps(l) + "\n" for l in [
            line("a", motion_text="Executive", dedupe_key=il),                   # IL: renamed under a new id
            line("b", motion_text="Executive", dedupe_key=il_2),                 # HB4340: same id as c, other PDF
            line("b", motion_text="Executive", dedupe_key=il),                   # ...two roll calls under "b"
            line("a~1", motion_text="Do Pass", dedupe_key=il),
            line("n", motion_text="Second", dedupe_key="[H]-285"),               # NC: renamed key, same id
            line("n", motion_text="Second", dedupe_key="https://www.ncleg.gov/Legislation/Votes/RollCallVoteTranscript/2025/H/285"),
            line("c1", motion_text="Set For Hearing", dedupe_key=ca),            # CA: a moving position
            line("c2", motion_text="Placed on suspense file", start_date="2026-08-03", dedupe_key=ca),
            line("s1", identifier="us-2026-upper-182", start_date="2026-06-22T09:40:00+00:00"),  # Congress: time fix
            line("s2", identifier="us-2026-upper-182", start_date="2026-06-22T21:40:00+00:00"),
        ]), encoding="utf-8")
        got = L.read_votes(path)
        self.assertEqual([v["motion_text"] for v in got], ["Do Pass", "Executive", "Second", "Set For Hearing", "Placed on suspense file", "m"])
        self.assertEqual(got[1]["dedupe_key"], il_2)
        self.assertEqual(got[5]["start_date"], "2026-06-22T21:40:00+00:00")

    def add_votes_noting(self, votes, seen=SEEN_1):
        findings = []
        L.append_votes(self.bill, [L.vote_event_line(v, seen) for v in votes], None, findings=findings)
        return findings

    def test_a_key_renamed_on_the_same_website_is_noted(self):
        # The case the reader would split: a new key of the same form on an identical vote.
        self.assertEqual(self.add_votes_noting([vote(dedupe_key="http://ilga.gov/v/10400HB1_1.pdf")]), [])
        found = self.add_votes_noting([vote(dedupe_key="https://ilga.gov/v/10400HB1_1.pdf")], seen=SEEN_2)
        self.assertEqual([(f["kind"], f["old_key"], f["new_key"], f["bill"]) for f in found],
                         [("renamed_key", "http://ilga.gov/v/10400HB1_1.pdf", "https://ilga.gov/v/10400HB1_1.pdf", "SF0001")])
        # Once logged under its new key, the vote matches itself: noted once.
        self.assertEqual(self.add_votes_noting([vote(dedupe_key="https://ilga.gov/v/10400HB1_1.pdf")], seen="2026-09-30T10:00:00+00:00"), [])

    def test_two_real_votes_with_identical_substance_are_not_a_rename(self):
        # Both keys are still in tonight's scrape: two PDFs, not one renamed.
        a, b = "https://ilga.gov/v/10400HB1_1.pdf", "https://ilga.gov/v/10400HB1_2.pdf"
        self.assertEqual(self.add_votes_noting([vote(dedupe_key=a)]), [])
        self.assertEqual(self.add_votes_noting([vote(dedupe_key=a), vote(dedupe_key=b)], seen=SEEN_2), [])

    def test_a_key_that_now_names_another_vote_is_noted(self):
        # NY's key holds "Vote N", the vote's place among the day's: if it moved, one key
        # would name another day's vote, with another motion and counts.
        key = "https://nyassembly.gov/leg/?bn=A01260&term=2025&Floor%26nbspVotes=Y&default_fld=&leg_video=Assembly Vote - Vote 2"
        self.add_votes_noting([vote(dedupe_key=key, motion="Third Reading", start="2026-01-12T00:00:00-05:00")])
        moved = vote(dedupe_key=key, motion="Motion to Amend", start="2026-01-13T00:00:00-05:00", counts=(("yes", 80), ("no", 60)))
        found = self.add_votes_noting([moved], seen=SEEN_2)
        self.assertEqual([(f["kind"], f["was"], f["now"]) for f in found],
                         [("key_names_another_vote", "2026-01-12 Third Reading", "2026-01-13 Motion to Amend")])

    def test_ordinary_nights_note_nothing(self):
        pdf = "https://ilga.gov/v/10400HB1_1.pdf"
        self.assertEqual(self.add_votes_noting([vote(motion="Executive", dedupe_key=pdf), vote(motion="Other", dedupe_key="https://ilga.gov/v/10400HB1_2.pdf")]), [])
        # Corrections as they come (IL renamed the motion; others fix counts or the date, one
        # at a time; across 35 states' logs only CA's moved positions changed all three),
        # a new vote, and NC's form change.
        self.assertEqual(self.add_votes_noting([vote(motion="Do Pass", dedupe_key=pdf, start="2026-02-18T18:10:05+00:00"),
                                                vote(motion="Third", dedupe_key="https://ilga.gov/v/10400HB1_3.pdf"),
                                                vote(motion="Other", dedupe_key="[H]-2")], seen=SEEN_2), [])

    # Likely renames (2027-01): noted for the one-time relabel; the log is written as main writes it.
    NJ = "S1379_upper_Reported_favorably_out_of_committee_SLA"
    NJ_D = NJ + "_2026-02-17"  # the vote's own start day
    PR = "https://public.senado.evotepr.com/api/reports/measures#29083"
    X = [{"option": "yes", "voter_name": "Anderson", "voter_id": "a", "note": ""}]
    Y = [{"option": "yes", "voter_name": "Cole", "voter_id": "c", "note": ""}]
    FIX = (("yes", 21), ("no", 10))

    def likely(self, found):
        return [(f["rule"], f["vote"], f["old_key"], f["new_key"]) for f in found if f.get("rule")]

    def test_a_key_that_gained_the_votes_day_is_a_likely_rename(self):
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        found = self.add_votes_noting([vote(dedupe_key=self.NJ_D)], seen=SEEN_2)
        self.assertEqual(self.likely(found), [("added_day", "identical", self.NJ, self.NJ_D)])
        self.assertEqual(found[0]["id"], lines(self.bill / L.VOTE_EVENT_LOG_FILE)[0]["id"])
        # Logged as main logs it: a second line under its new key, read as a second vote until the relabel.
        self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 2)
        self.assertEqual(len(L.read_votes(self.bill / L.VOTE_EVENT_LOG_FILE)), 2)
        # Once logged, the new key matches its own line: noted once.
        self.assertEqual(self.add_votes_noting([vote(dedupe_key=self.NJ_D)], seen="2026-09-30T10:00:00+00:00"), [])

    def test_a_dated_key_on_a_corrected_vote_is_a_likely_rename_that_differs(self):
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        found = self.add_votes_noting([vote(dedupe_key=self.NJ_D, counts=self.FIX)], seen=SEEN_2)
        self.assertEqual(self.likely(found), [("added_day", "differs", self.NJ, self.NJ_D)])

    def test_a_key_that_lost_a_day_is_not_a_likely_rename(self):
        # It could be an undated key that names a vote of another day.
        self.add_votes_noting([vote(dedupe_key=self.NJ_D)])
        self.assertEqual(self.likely(self.add_votes_noting([vote(dedupe_key=self.NJ)], seen=SEEN_2)), [])

    def test_a_dated_key_isnt_a_likely_rename_while_the_old_key_is_still_scraped(self):
        self.add_votes_noting([vote(dedupe_key=self.NJ, rows=self.X)])
        found = self.add_votes_noting([vote(dedupe_key=self.NJ, rows=self.X), vote(dedupe_key=self.NJ_D, rows=self.Y)], seen=SEEN_2)
        self.assertEqual(self.likely(found), [])

    def test_of_a_dated_key_and_its_numbered_twin_only_the_one_identical_to_the_logged_vote_is_likely(self):
        # NJ's `_2` twins (A6319): the old vote comes back under one key, a new roll call under the other.
        for order in ((self.NJ_D, self.Y, self.NJ_D + "_2", self.X), (self.NJ_D + "_2", self.X, self.NJ_D, self.Y)):
            with self.subTest(order=order[0][-14:]):
                (self.bill / L.VOTE_EVENT_LOG_FILE).unlink(missing_ok=True)
                self.add_votes_noting([vote(dedupe_key=self.NJ, rows=self.X)])
                tonight = [vote(dedupe_key=order[0], rows=order[1]), vote(dedupe_key=order[2], rows=order[3])]
                found = self.add_votes_noting(tonight, seen=SEEN_2)
                self.assertEqual(self.likely(found), [("added_part", "identical", self.NJ, self.NJ_D + "_2")])
                self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 3)  # as main
                # The night after, both keys match their own lines.
                self.assertEqual(self.add_votes_noting(tonight, seen="2026-09-30T10:00:00+00:00"), [])

    def test_an_old_key_of_two_days_is_no_likely_rename(self):
        # NJ's undated key sometimes named roll calls of two days (S3612, 06-24 and 06-28).
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        self.add_votes_noting([vote(dedupe_key=self.NJ, start="2026-02-20T10:00:00+00:00", counts=self.FIX)], seen=SEEN_2)
        self.assertEqual({l["vote_event"]["start_date"][:10] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)}, {"2026-02-17", "2026-02-20"})
        self.assertEqual(self.likely(self.add_votes_noting([vote(dedupe_key=self.NJ_D)], seen="2026-09-30T10:00:00+00:00")), [])

    def test_a_key_that_gained_a_separated_part_is_a_likely_rename(self):
        self.add_votes_noting([vote(dedupe_key=self.PR)])
        found = self.add_votes_noting([vote(dedupe_key=self.PR + "-0003")], seen=SEEN_2)
        self.assertEqual(self.likely(found), [("added_part", "identical", self.PR, self.PR + "-0003")])

    def test_a_scrape_that_holds_the_renamed_key_twice_is_still_a_likely_rename(self):
        self.add_votes_noting([vote(dedupe_key=self.PR)])
        found = self.add_votes_noting([vote(dedupe_key=self.PR + "-0003"), vote(dedupe_key=self.PR + "-0003")], seen=SEEN_2)
        self.assertEqual(self.likely(found), [("added_part", "identical", self.PR, self.PR + "-0003")])

    def test_a_separated_part_on_a_changed_vote_is_no_likely_rename(self):
        self.add_votes_noting([vote(dedupe_key=self.PR)])
        self.assertEqual(self.add_votes_noting([vote(dedupe_key=self.PR + "-0003", counts=self.FIX)], seen=SEEN_2), [])

    def ambiguous(self, found):
        return sorted((f["rule"], f["old_key"], f["new_key"], tuple(f["new_keys"])) for f in found if f.get("vote") == "ambiguous")

    def test_two_new_keys_identical_to_one_old_vote_are_an_ambiguous_pair_each(self):
        # Which one is the old vote renamed, and which a new roll call, is for a person to decide: both are noted,
        # each with every candidate, and the relabel leaves them alone.
        self.add_votes_noting([vote(dedupe_key=self.PR)])
        found = self.add_votes_noting([vote(dedupe_key=self.PR + "-0003"), vote(dedupe_key=self.PR + "-0004")], seen=SEEN_2)
        both = (self.PR + "-0003", self.PR + "-0004")
        self.assertEqual(self.ambiguous(found), [("added_part", self.PR, k, both) for k in both])
        self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 3)  # as main

    def test_neighbouring_roll_calls_are_no_likely_rename(self):
        # Keys that differ in the middle, or a digit more: RI 22710/22716 (checked at the source), PA's committee
        # rollcallid=1628/1629, id=2271/22710. Main's own renamed_key check still applies to them, as before.
        ri = "https://status.rilegislature.gov/votereport.asp?id="
        pa = "https://www.palegis.us/house/committees/roll-call-votes/vote-summary?rollcallid="
        for old, new in ((ri + "22710", ri + "22716"), (pa + "1628", pa + "1629"), (ri + "2271", ri + "22710")):
            with self.subTest(new=new[-12:]):
                (self.bill / L.VOTE_EVENT_LOG_FILE).unlink(missing_ok=True)
                self.add_votes_noting([vote(dedupe_key=old)])
                self.assertEqual(self.likely(self.add_votes_noting([vote(dedupe_key=new)], seen=SEEN_2)), [])
                both = self.add_votes_noting([vote(dedupe_key=old), vote(dedupe_key=new)], seen="2026-09-30T10:00:00+00:00")
                self.assertEqual(self.likely(both), [])

    def test_noting_changes_no_byte_of_the_log(self):
        # The same nights, with findings on and off, write the same bytes, and both rules run in them.
        other = dict(motion="Third reading", counts=(("yes", 30), ("no", 1)))
        nights = [[vote(dedupe_key=self.NJ), vote(dedupe_key=self.PR, **other)],
                  [vote(dedupe_key=self.NJ_D, counts=self.FIX), vote(dedupe_key=self.PR + "-0003", **other)],
                  [vote(dedupe_key=self.NJ_D, counts=self.FIX), vote(dedupe_key=self.PR + "-0003", **other),
                   vote(dedupe_key=self.PR + "-0003", **other)]]
        written, noted = [], []
        for noting in (True, False):
            (self.bill / L.VOTE_EVENT_LOG_FILE).unlink(missing_ok=True)
            found = [] if noting else None
            for i, night in enumerate(nights):
                L.append_votes(self.bill, [L.vote_event_line(v, f"2026-09-{10 + i}T10:00:00+00:00") for v in night], None, findings=found)
            written.append((self.bill / L.VOTE_EVENT_LOG_FILE).read_bytes())
            noted.append(found)
        self.assertEqual(written[0], written[1])
        self.assertEqual(sorted(f["rule"] for f in noted[0]), ["added_day", "added_part"])

    def test_a_likely_rename_names_every_old_id_the_new_id_the_path_and_the_night(self):
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        [found] = self.add_votes_noting([vote(dedupe_key=self.NJ_D)], seen=SEEN_2)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual((found["kind"], found["old_ids"], found["new_id"], found["first_seen"], found["path"]),
                         ("likely_rename", [got[0]["id"]], got[1]["id"], SEEN_2, "bill"))

    def test_a_corrected_dated_key_with_a_numbered_twin_is_no_likely_rename(self):
        # Which of the two is the old vote corrected can't be told: K_D may be a new roll call, and K_D_2 the old
        # vote corrected.
        corrected = [dict(self.X[0], voter_name="Anderson Jr.")]
        self.add_votes_noting([vote(dedupe_key=self.NJ, rows=self.X)])
        found = self.add_votes_noting([vote(dedupe_key=self.NJ_D, rows=self.Y), vote(dedupe_key=self.NJ_D + "_2", rows=corrected)], seen=SEEN_2)
        self.assertEqual(self.likely(found), [])

    def test_a_dated_key_on_another_motion_is_no_likely_rename(self):
        # A partial scrape: the old vote is missing, and a new roll call of that day has a dated key.
        self.add_votes_noting([vote(dedupe_key=self.NJ, rows=self.X)])
        self.assertEqual(self.likely(self.add_votes_noting([vote(dedupe_key=self.NJ_D, rows=self.Y, motion="Other motion")], seen=SEEN_2)), [])

    def test_two_identical_dated_keys_are_an_ambiguous_pair_each(self):
        # NJ's A4071 upper: "..._3RDG_FINAL_PASSAGE" became both "..._2026-03-23" and "..._2026-03-23_2", identical.
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        found = self.add_votes_noting([vote(dedupe_key=self.NJ_D), vote(dedupe_key=self.NJ_D + "_2")], seen=SEEN_2)
        both = (self.NJ_D, self.NJ_D + "_2")
        self.assertEqual(self.ambiguous(found), [("added_day", self.NJ, self.NJ_D, both), ("added_part", self.NJ, self.NJ_D + "_2", both)])
        self.assertEqual([f for f in found if f.get("rule") and f["vote"] != "ambiguous"], [])
        # new_id is only a hint (main's ids leave the key out). Since #685 a new vote's ~hash id is checked to be
        # free, so the twins get one id each; each new line is still found by (new_key, night).
        self.assertEqual(len({f["new_id"] for f in found if f.get("rule")}), 2)
        logged = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        for key in both:
            self.assertEqual(len([l for l in logged if l["vote_event"]["dedupe_key"] == key and l["first_seen"] == SEEN_2]), 1)
        # A night later both keys match their own lines.
        self.assertEqual(self.add_votes_noting([vote(dedupe_key=self.NJ_D), vote(dedupe_key=self.NJ_D + "_2")], seen="2026-09-30T10:00:00+00:00"), [])

    def test_a_key_logged_before_tonight_is_no_ambiguous_candidate(self):
        # A4071 lower: "..._2026-03-23_2" was logged in October; in December the plain dated key is the rename.
        self.add_votes_noting([vote(dedupe_key=self.NJ)])
        self.add_votes_noting([vote(dedupe_key=self.NJ), vote(dedupe_key=self.NJ_D + "_2", counts=self.FIX)], seen=SEEN_2)
        found = self.add_votes_noting([vote(dedupe_key=self.NJ_D), vote(dedupe_key=self.NJ_D + "_2", counts=self.FIX)],
                                      seen="2026-09-30T10:00:00+00:00")
        self.assertEqual(self.likely(found), [("added_day", "identical", self.NJ, self.NJ_D)])

    def test_a_version_the_failure_table_flags_is_not_scraped(self):
        # TN's empty roll call: tonight's copy of the old key is a failed scrape, not the old key still scraped.
        self.add_votes([vote(dedupe_key=self.NJ)], state="tn")
        findings = []
        L.append_votes(self.bill, [L.vote_event_line(v, SEEN_2) for v in (vote(dedupe_key=self.NJ, rows=[]), vote(dedupe_key=self.NJ_D))],
                       "tn", findings=findings)
        self.assertEqual(self.likely(findings), [("added_day", "identical", self.NJ, self.NJ_D)])

    def test_a_night_that_renames_every_key_of_a_big_bill_is_quick(self):
        # Congress and budget bills can hold hundreds of votes; a night over the time limit commits nothing.
        # 500 votes, every key renamed (https, and NJ's added day), findings on: a small multiple of findings off.
        def v(key, i):
            return {"dedupe_key": key, "motion_text": f"m{i}", "start_date": "2026-02-17T10:00:00+00:00", "organization": "o",
                    "counts": [{"option": "yes", "value": i}], "votes": [{"voter_name": "A", "option": "yes"}], "identifier": ""}
        for old, new in ((lambda i: f"http://x.gov/v?id={i}", lambda i: f"https://x.gov/v?id={i}"),
                         (lambda i: f"K{i}_upper_M", lambda i: f"K{i}_upper_M_2026-02-17"),
                         (lambda i: f"K_upper_M{i}", lambda i: f"K_upper_M{i}_2026-02-17")):
            took = {}
            for findings in (None, []):
                (self.bill / L.VOTE_EVENT_LOG_FILE).unlink(missing_ok=True)
                L.append_votes(self.bill, [L.vote_event_line(v(old(i), i), SEEN_1) for i in range(500)])
                t = time.perf_counter()
                L.append_votes(self.bill, [L.vote_event_line(v(new(i), i), SEEN_2) for i in range(500)], findings=findings)
                took[findings is None] = time.perf_counter() - t
            with self.subTest(new=new(1)):
                self.assertLess(took[False], max(5 * took[True], 2.0), took)

    def test_a_logged_line_without_an_id_doesnt_stop_the_writer(self):
        # ND/TN's failure table looks up each of tonight's versions' logged version. A logged line with no id that
        # main's writer never looks up (tonight's first vote, by identifier, is logged first and the second matches
        # that) must not raise there either, with findings on or off; the log is main's.
        base = {"start_date": "2026-02-17T10:00:00+00:00", "motion_text": "m", "organization": '~{"classification": "upper"}',
                "votes": []}
        logged = {**base, "dedupe_key": self.NJ, "counts": [{"option": "yes", "value": 1}]}
        tonight = [{**base, "identifier": "R1", "counts": []}, {**base, "dedupe_key": self.NJ, "counts": []}]
        for state, findings in (("tn", None), ("nd", None), ("tn", [])):
            with self.subTest(state=state, findings=findings):
                (self.bill / L.VOTE_EVENT_LOG_FILE).write_text(json.dumps({"vote_event": logged}) + "\n")
                L.append_votes(self.bill, [L.vote_event_line(copy.deepcopy(v), SEEN_2) for v in tonight], state, findings=findings)
                self.assertEqual(len(lines(self.bill / L.VOTE_EVENT_LOG_FILE)), 2)

    def test_two_roll_calls_on_one_motion_are_two_votes(self):
        # PA HB 1549: roll calls 649 and 650 on the same tabling motion, same time.
        self.add_votes([vote(counts=(("yes", 15), ("no", 8))), vote(counts=(("yes", 11), ("no", 14)), result="fail")])
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(len(got), 2)
        self.assertNotEqual(got[0]["id"], got[1]["id"])

    def test_votes_that_differ_only_in_their_key_never_share_an_id(self):
        # Three roll call PDFs with equal counts on one day (IL HB 4340's shape): the old file name is taken,
        # and so is its "~hash" (the hash leaves the key out), so the third needs an id of its own.
        pdfs = [f"https://ilga.gov/v/10400HB1_{n}.pdf" for n in (1, 2, 3)]
        self.assertEqual(self.add_votes([vote(dedupe_key=k) for k in pdfs[:2]]), 2)
        self.assertEqual(self.add_votes([vote(dedupe_key=k) for k in pdfs], seen=SEEN_2), 1)  # a new roll call
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(len({l["id"] for l in got}), 3)
        # each vote keeps matching its own line: nothing more on later nights, and a correction of one
        # goes under its own id
        self.assertEqual(self.add_votes([vote(dedupe_key=k) for k in pdfs], seen="2026-09-30T10:00:00+00:00"), 0)
        fixed = [vote(dedupe_key=pdfs[0]), vote(dedupe_key=pdfs[1]), vote(dedupe_key=pdfs[2], counts=(("yes", 21), ("no", 10)))]
        self.assertEqual(self.add_votes(fixed, seen="2026-10-01T10:00:00+00:00"), 1)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(got[-1]["id"], got[2]["id"])
        self.assertEqual(len({l["id"] for l in got}), 3)

    def test_a_free_id_is_kept_as_it_is(self):
        # Ids that were free are made exactly as before: existing lines, and the next night's, don't change.
        self.add_votes([vote(dedupe_key="https://ilga.gov/v/10400HB1_1.pdf"), vote(dedupe_key="https://ilga.gov/v/10400HB1_2.pdf")])
        ids = [l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)]
        self.assertEqual(ids[0], "20260217T181005Z.vote_event.pass.upper")
        self.assertEqual(ids[1], "20260217T181005Z.vote_event.pass.upper~" + L._short_hash(L.vote_keys(vote())))

    def test_same_old_filename_different_votes_both_kept(self):
        # The old layout overwrote these (same second, result, chamber).
        self.add_votes([vote(motion="Amendment 1 adopted"), vote(motion="Amendment 2 adopted")])
        ids = [l["id"] for l in lines(self.bill / L.VOTE_EVENT_LOG_FILE)]
        self.assertEqual(ids[0], "20260217T181005Z.vote_event.pass.upper")
        self.assertTrue(ids[1].startswith("20260217T181005Z.vote_event.pass.upper~"))

    def test_vote_without_a_date_is_still_logged(self):
        self.add_votes([vote(start=None)])
        [line] = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertTrue(line["id"].startswith("unknown"))


class ConversionTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name)
        self.session = self.repo / "country:us" / "state:wy" / "sessions" / "2025"
        self.bill = self.session / "bills" / "SF0015"
        (self.bill / "logs").mkdir(parents=True)
        (self.session / "logs").mkdir()
        old_action = {"action": L.action_line(action("Introduced", cls=["introduction"]), "SF0015", SOURCES, "2025", None)["action"], "bill_id": "SF0015"}
        older_action = {"action": L.action_line(action("Number assigned", date="2024-12-05T02:27:42+00:00"), "SF0015", SOURCES, "2025", None)["action"], "bill_id": "SF0015"}
        self.write("20250114T210515Z.classification.introduction.upper.json", old_action)
        self.write("20241205T022742Z_number_assigned.json", older_action)
        self.write("20260217T181005Z.vote_event.pass.upper.json", vote())
        (self.bill / "logs" / "notes.txt").write_text("not a log")
        (self.bill / "metadata.json").write_text(json.dumps({"actions": [
            dict(action("Introduced", cls=["introduction"]), _processing={"log_file_created": "2026-07-01T07:00:00Z"}),
        ]}))
        for name in os.listdir(self.bill / "logs"):
            if name.endswith(".json"):
                os.symlink(f"../bills/SF0015/logs/{name}", self.session / "logs" / name)

    def tearDown(self):
        self._tmp.cleanup()

    def write(self, name, obj):
        (self.bill / "logs" / name).write_text(json.dumps(obj, indent=2))

    def test_convert_repo(self):
        self.assertTrue(L.has_legacy_logs(self.repo))
        stats = L.convert_repo(self.repo).as_dict()
        self.assertEqual(stats["files_folded"], 3)
        self.assertEqual(stats["symlinks_removed"], 3)
        self.assertEqual(len(stats["left_in_place"]), 1)  # notes.txt: unknown, kept
        self.assertTrue((self.bill / "logs" / "notes.txt").exists())
        self.assertFalse((self.session / "logs").exists())

        acts = lines(self.bill / L.ACTION_LOG_FILE)
        # Converted entries are ordered by the government's date (what the old filenames sorted by).
        self.assertEqual([a["id"] for a in acts], ["20241205T022742Z_number_assigned", "20250114T210515Z.classification.introduction.upper"])
        # first_seen from metadata.json's _processing.log_file_created where the pipeline recorded it.
        self.assertEqual([a["first_seen"] for a in acts], [None, "2026-07-01T07:00:00Z"])
        [v] = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(v["id"], "20260217T181005Z.vote_event.pass.upper")
        self.assertIsNone(v["first_seen"])  # filled in by the backfill from raw history

    def test_old_action_shape_is_converted_not_merged(self):
        # GA HB 14: two "Senate Committee Favorably Reported By Substitute" actions
        # (Mar 27 and Mar 31) stored in OpenStates' own action shape.
        for day in ("27", "31"):
            self.write(f"202503{day}T000000Z_senate_committee_favorably_reported_by_substitute.json", {
                "action": {"description": "Senate Committee Favorably Reported  By Substitute", "date": f"2025-03-{day}",
                           "organization_id": '~{"classification": "upper"}', "classification": ["committee-passage-favorable"],
                           "related_entities": []},
                "bill_id": "HB 14"})
        L.convert_bill(self.bill)
        got = [a for a in lines(self.bill / L.ACTION_LOG_FILE) if "Favorably" in a["action"]["description"]]
        self.assertEqual([a["action"]["occurred_at"] for a in got], ["2025-03-27", "2025-03-31"])
        a = got[0]["action"]
        self.assertEqual(sorted(a), sorted(["description", "occurred_at", "jurisdiction_id", "session_id", "entity_type", "classifications", "related_entities", "sources"]))
        self.assertEqual(a["session_id"], "2025")
        self.assertEqual(a["classifications"], ["committee-passage-favorable"])
        self.assertEqual(got[0]["chamber"], "upper")

    def test_convert_is_idempotent(self):
        L.convert_repo(self.repo)
        snapshot = {p: p.read_bytes() for p in self.bill.glob("*.jsonl")}
        again = L.convert_repo(self.repo).as_dict()
        self.assertEqual(again["files_folded"], 0)
        self.assertEqual({p: p.read_bytes() for p in self.bill.glob("*.jsonl")}, snapshot)

    def test_converted_lines_go_before_newer_ones(self):
        later = L.action_line(action("Signed", date="2025-02-24"), "SF0015", SOURCES, "2025", SEEN_2)
        dup = L.action_line(action("Introduced", cls=["introduction"]), "SF0015", SOURCES, "2025", SEEN_2)
        L.append_actions(self.bill, [later, dup])
        L.convert_bill(self.bill)
        acts = lines(self.bill / L.ACTION_LOG_FILE)
        self.assertEqual([a["action"]["description"] for a in acts], ["Number assigned", "Introduced", "Signed"])

    def test_duplicate_action_keeps_backfill_line_with_old_id_and_earlier_first_seen(self):
        # The old file says 2026-07-01 (a reformat's run time); the backfill saw it
        # in the 2026-09-28 scrape, so the old stamp is earlier and wins here.
        dup = L.action_line(action("Introduced", cls=["introduction"]), "SF0015", SOURCES, "2025", SEEN_1)
        dup["id"] = "20250114T210515Z.classification.introduction.upper~abcd1234"  # backfill had a collision
        L.append_actions(self.bill, [dup])
        stats = L.convert_bill(self.bill)
        acts = lines(self.bill / L.ACTION_LOG_FILE)
        [intro] = [a for a in acts if a["action"]["description"] == "Introduced"]
        self.assertEqual(intro["id"], "20250114T210515Z.classification.introduction.upper")
        self.assertEqual(intro["first_seen"], "2026-07-01T07:00:00Z")
        self.assertEqual(stats.duplicates_dropped, 1)

    def test_duplicate_action_takes_backfill_first_seen_when_earlier(self):
        early = "2025-11-27T10:00:00+00:00"
        L.append_actions(self.bill, [L.action_line(action("Introduced", cls=["introduction"]), "SF0015", SOURCES, "2025", early)])
        L.convert_bill(self.bill)
        [intro] = [a for a in lines(self.bill / L.ACTION_LOG_FILE) if a["action"]["description"] == "Introduced"]
        self.assertEqual(intro["first_seen"], early)

    def test_duplicate_vote_keeps_backfill_first_seen_and_old_id(self):
        backfilled = L.vote_event_line(vote(), SEEN_1)
        backfilled["id"] = "something_else"
        L.append_votes(self.bill, [backfilled])
        L.convert_bill(self.bill)
        [v] = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual(v["id"], "20260217T181005Z.vote_event.pass.upper")
        self.assertEqual(v["first_seen"], SEEN_1)  # the old file had null

    def test_conversion_keeps_a_backfilled_revert(self):
        # The backfill logged A, B, then A again (a real revert); conversion keeps all three.
        b = vote()
        b["votes"][1]["option"] = "yes"
        for v, seen in ((vote(), SEEN_1), (b, SEEN_2), (vote(), "2026-09-30T10:00:00+00:00")):
            L.append_votes(self.bill, [L.vote_event_line(v, seen)])
        L.convert_bill(self.bill)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual([v["vote_event"]["votes"][1]["option"] for v in got], ["no", "yes", "no"])
        self.assertEqual(len({v["id"] for v in got}), 1)

    def test_older_vote_version_goes_first_under_the_same_id(self):
        # The old file holds 20-11; the raw history only ever saw 21-10 then 21-9.
        # (Counts are part of the fallback key, so the roll-call identifier is what
        # makes these one vote.)
        self.write("20260217T181005Z.vote_event.pass.upper.json", vote(identifier="RC 12"))
        L.append_votes(self.bill, [L.vote_event_line(vote(identifier="RC 12", counts=(("yes", 21), ("no", 10))), SEEN_1)])
        L.append_votes(self.bill, [L.vote_event_line(vote(identifier="RC 12", counts=(("yes", 21), ("no", 9))), SEEN_2)])
        L.convert_bill(self.bill)
        got = lines(self.bill / L.VOTE_EVENT_LOG_FILE)
        self.assertEqual([[c["value"] for c in v["vote_event"]["counts"]] for v in got], [[20, 11], [21, 10], [21, 9]])
        self.assertEqual({v["id"] for v in got}, {"20260217T181005Z.vote_event.pass.upper"})
        self.assertEqual([v["first_seen"] for v in got], [None, SEEN_1, SEEN_2])

    def test_existing_new_layout_lines_keep_their_order(self):
        # Two nights, appended in first-seen order (the second backdated).
        L.append_actions(self.bill, [L.action_line(action("Signed", date="2025-03-01"), "SF0015", SOURCES, "2025", SEEN_1)])
        L.append_actions(self.bill, [L.action_line(action("Amended", date="2025-02-01"), "SF0015", SOURCES, "2025", SEEN_2)])
        L.convert_bill(self.bill)
        got = [a["action"]["description"] for a in lines(self.bill / L.ACTION_LOG_FILE)]
        self.assertEqual(got, ["Number assigned", "Introduced", "Signed", "Amended"])

    def test_one_batch_reads_forwards(self):
        tmp = self.bill.parent / "fresh"
        tmp.mkdir()
        L.append_actions(tmp, [L.action_line(action(d, date=f"2025-0{m}-01"), "SF0015", SOURCES, "2025", SEEN_1)
                               for d, m in (("third", 3), ("first", 1), ("second", 2))])
        got = [a["action"]["description"] for a in lines(tmp / L.ACTION_LOG_FILE)]
        self.assertEqual(got, ["first", "second", "third"])

    def test_conversion_keeps_a_rewordings_shared_id(self):
        # Backfilled: "Signed" then its new wording, one id. The old files hold neither.
        before = [action("Signed", date="2025-02-24")]
        after = [action("Signed by Governor", date="2025-02-24")]
        L.append_actions(self.bill, [L.action_line(before[0], "SF0015", SOURCES, "2025", SEEN_1)])
        L.append_actions(self.bill, [L.action_line(after[0], "SF0015", SOURCES, "2025", SEEN_2)],
                         rewordings=L.find_rewordings(before, after))
        L.convert_bill(self.bill)
        got = [a for a in lines(self.bill / L.ACTION_LOG_FILE) if a["action"]["description"].startswith("Signed")]
        self.assertEqual([a["action"]["description"] for a in got], ["Signed", "Signed by Governor"])
        self.assertEqual(got[0]["id"], got[1]["id"])
        self.assertNotIn("~", got[0]["id"])

    def test_old_logs_folder_jsonl_is_folded(self):
        # IL, 2026-09-22..25: the formatter wrote {"action", "bill_id"} lines to
        # bills/<id>/logs/action_logs.jsonl (Taha's first JSONL step).
        amended = L.action_line(action("Added Co-Sponsor Rep. Regan Deering", date="2026-09-21"), "SF0015", SOURCES, "2025", None)
        intro = L.action_line(action("Introduced", cls=["introduction"]), "SF0015", SOURCES, "2025", None)  # also an old .json file
        (self.bill / "logs" / L.ACTION_LOG_FILE).write_text(
            "".join(json.dumps({"action": l["action"], "bill_id": "SF0015"}) + "\n" for l in (amended, intro)))
        stats = L.convert_bill(self.bill)
        self.assertNotIn(str(self.bill / "logs" / L.ACTION_LOG_FILE), stats.left_in_place)
        self.assertFalse((self.bill / "logs" / L.ACTION_LOG_FILE).exists())
        acts = lines(self.bill / L.ACTION_LOG_FILE)
        self.assertEqual([a["id"] for a in acts], [
            "20241205T022742Z_number_assigned",
            "20250114T210515Z.classification.introduction.upper",
            "20260921T000000Z_added_cosponsor_rep_regan_deering",
        ])

    def test_a_line_break_character_in_an_old_jsonl_is_not_a_new_line(self):
        # The old writer kept U+2028 as it is; split there, the file read as damaged and stayed.
        line = L.action_line(action("Added\u2028Co-Sponsor", date="2026-09-21"), "SF0015", SOURCES, "2025", None)
        old = self.bill / "logs" / L.ACTION_LOG_FILE
        old.write_text(L.dumps({"action": line["action"], "bill_id": "SF0015"}) + "\n", encoding="utf-8")
        stats = L.convert_bill(self.bill)
        self.assertNotIn(str(old), stats.left_in_place)
        self.assertFalse(old.exists())
        self.assertIn("Added\u2028Co-Sponsor", (self.bill / L.ACTION_LOG_FILE).read_text(encoding="utf-8"))

    def test_unrecognised_line_leaves_the_old_jsonl_in_place(self):
        (self.bill / "logs" / L.ACTION_LOG_FILE).write_text('{"something": "else"}\n')
        stats = L.convert_bill(self.bill)
        self.assertIn(str(self.bill / "logs" / L.ACTION_LOG_FILE), stats.left_in_place)
        self.assertTrue((self.bill / "logs" / L.ACTION_LOG_FILE).exists())

    def test_session_symlink_folder_keeps_real_files(self):
        (self.session / "logs" / "real.json").write_text("{}")
        stats = L.convert_repo(self.repo).as_dict()
        self.assertIn(str(self.session / "logs" / "real.json"), stats["left_in_place"])
        self.assertTrue((self.session / "logs" / "real.json").exists())


if __name__ == "__main__":
    unittest.main()
