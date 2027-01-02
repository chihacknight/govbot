#!/usr/bin/env python3
"""Offline tests for build.py on any repo: a state with no settings, a session other than the one its settings
were checked on, and a repo holding several sessions (sessions.py). Made-up repos, no network.

    cd actions/substance && python3 test_build.py      (needs jsonschema)
"""
import csv, hashlib, json, os, re, shutil, subprocess, sys, tempfile, unittest, warnings

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import sessions  # noqa: E402
# No git identity needed on the machine: the commits these tests make (and commit.py/lean.py make) use this one.
for _k, _v in (("AUTHOR_NAME", "t"), ("AUTHOR_EMAIL", "t@example.org"), ("COMMITTER_NAME", "t"),
               ("COMMITTER_EMAIL", "t@example.org")):
    os.environ.setdefault(f"GIT_{_k}", _v)
TX_CHECKED = json.load(open(f"{HERE}/states.json"))["tx"]["checked_on"]
PDF = b"%PDF made up"
# As govbot extract writes it: its header lines, a line of '=', the words.
TEXT = ("Extracted With: pdfplumber\nExtractor Version: pdfplumber 0.11.4\n\n" + "=" * 80 + "\n\n"
        + "AN ACT relating to something the bill does, in more than a few words. " * 5 + "\n")


def write(path, data):
    with open(path, "wb" if isinstance(data, bytes) else "w") as f:
        f.write(data)


def git(repo, *a):
    return subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True, check=True).stdout.strip()


def make_bill(repo, st, sess, bill, with_text=True):
    d = f"{repo}/country:us/state:{st}/sessions/{sess}/bills/{bill}"
    os.makedirs(f"{d}/files")
    md = {"identifier": bill, "title": f"A made-up bill {bill}", "subject": [], "abstracts": [], "documents": [],
          "versions": [{"note": "Introduced", "date": "2027-01-10",
                        "links": [{"url": f"https://example.org/{bill}.pdf", "media_type": "application/pdf"}]}]
          if with_text else []}
    write(f"{d}/metadata.json", json.dumps(md))
    if with_text:
        write(f"{d}/files/{bill}_Introduced.pdf", PDF)
        write(f"{d}/files/{bill}_Introduced_extracted.txt", TEXT)


def commit_all(repo):
    git(os.path.dirname(repo), "init", "-q", "-b", "main", repo)
    write(f"{repo}/README.md", "# Made up\n")
    git(repo, "add", "-A")
    git(repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-q", "-m", "seed")


class RepoCase(unittest.TestCase):
    """A made-up repo and out folder, and how to build and read them."""
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo, self.out = f"{self.tmp.name}/repo", f"{self.tmp.name}/out"

    def tearDown(self):
        self.tmp.cleanup()

    def build(self, st, *more, out=None):
        return subprocess.run([sys.executable, "-I", f"{HERE}/build.py", st, "--repo", self.repo, "--out",
                               out or self.out, *more], capture_output=True, text=True)

    def lines(self, st, sess, bill, out=None):
        with open(f"{out or self.out}/{st}/{sess}/{bill}/substance.jsonl") as f:
            return [json.loads(x) for x in f]

    def codes(self, l):
        return {c["code"] for c in l["not_checked"]}


class AnyRepo(RepoCase):

    def test_a_crashed_check_leaves_no_old_checks(self):
        """Review #480, 1: the run's checks.json is removed before the checks run, so a crash in them (here a
        check.run that raises) can't leave the last run's passing one for commit.py."""
        make_bill(self.repo, "tx", TX_CHECKED, "HB1")
        commit_all(self.repo)
        self.assertEqual(self.build("tx").returncode, 0)
        self.assertTrue(os.path.exists(f"{self.out}/tx.checks.json"))
        crash = ("import runpy, sys; sys.path.insert(0, %r); import check; check.run = lambda *a, **k: 1 / 0; "
                 "sys.argv = [%r, 'tx', '--repo', %r, '--out', %r]; runpy.run_path(sys.argv[0], run_name='__main__')"
                 % (HERE, f"{HERE}/build.py", self.repo, self.out))
        r = subprocess.run([sys.executable, "-c", crash], capture_output=True, text=True)
        self.assertIn("ZeroDivisionError", r.stderr)
        self.assertFalse(os.path.exists(f"{self.out}/tx.checks.json"))

    def test_a_state_with_no_settings(self):
        self.assertEqual(sessions.settings("fl"), {})  # no settings (an entry with only a rebuild token is none)
        make_bill(self.repo, "fl", "2027", "HB1")
        make_bill(self.repo, "fl", "2027", "HB2", with_text=False)
        commit_all(self.repo)
        r = self.build("fl")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        stats = json.load(open(f"{self.out}/fl.stats.json"))
        self.assertEqual((stats["session"], stats["settings"], stats["bills"]), ("2027", "state_settings_unchecked", 2))
        for bill in ("HB1", "HB2"):
            ls = self.lines("fl", "2027", bill)
            self.assertTrue(ls)
            for l in ls:  # every line says the state's sources weren't checked
                self.assertIn("state_settings_unchecked", self.codes(l), l)
                self.assertNotIn("settings_checked_on_other_session", self.codes(l))
        text = [l for l in self.lines("fl", "2027", "HB1") if l["status"] == "have" and l["how"] == "extracted"]
        self.assertEqual(len(text), 1)
        self.assertEqual((text[0]["source"], text[0]["extractor"]["tool_used"]), ("pdf_text", "pdfplumber"))
        self.assertTrue(json.load(open(f"{self.out}/fl.checks.json"))["ok"])

    def test_a_version_whose_name_was_too_long_is_found_under_the_cut_name(self):
        # the same name as actions/extract/test_two_branch.py MP_CAPPED: extract saves it so, the builder reads it so
        url = "https://cnmileg.net/documents/files/23rd%20update/TLL%2024-3%20(SLB%2024-01%20D1%20To%20amend%20the%20Tinian%20Local%20Law%2021-09%20to%20provide%20for%20regulatorily%20compliant%20internt%20gaming%3B%20to%20authorize%20the%20establishment%20of%20the%20Tinian%20Stable%20Token%3B%20and%20for%20other%20purposes).pdf"
        capped = "TLL%2024-3%20(SLB%2024-01%20D1%20To%20amend%20the%20Tinian%20Local%20Law%2021-09%20to%20provide%20for%20regulatorily%20compliant%20internt%20gaming%3B%20to%20authorize%20the%20establishment%20of%20the%20Tinian%20Stable%20Token%3_81c36096ad61.pdf"
        make_bill(self.repo, "fl", "2027", "HB1", with_text=False)
        d = f"{self.repo}/country:us/state:fl/sessions/2027/bills/HB1"
        md = json.load(open(f"{d}/metadata.json"))
        md["versions"] = [{"note": "T.L.L. 24-03", "date": "2027-01-10", "links": [{"url": url, "media_type": "application/pdf"}]}]
        write(f"{d}/metadata.json", json.dumps(md))
        write(f"{d}/files/{capped}", PDF)
        write(f"{d}/files/{capped[:-len('.pdf')]}_extracted.txt", TEXT)
        commit_all(self.repo)
        r = self.build("fl")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = [l for l in self.lines("fl", "2027", "HB1") if l["source"] == "pdf_text"]
        self.assertEqual([l["status"] for l in got], ["have"], got)
        self.assertTrue(got[0]["original"]["path"].endswith("/" + capped), got[0]["original"])

    def test_an_empty_field_is_none_for_this_bill_only_where_the_map_says_we_collect_it(self):
        # quirks #4, #8, #148, #465: a field read (here the defaults: no settings) but not collected stayed
        # "none for this bill", which said the state has none. ID has settings since 2027-01 (they read `subject`
        # too, so its case still shows the rule); the others have none.
        for st in ("pa", "ia", "id", "wa"):
            if st != "id":
                self.assertEqual(sessions.settings(st), {})
            make_bill(self.repo, st, "2025-2026", "HB1")
        d = f"{self.repo}/country:us/state:ia/sessions/2025-2026/bills/HB2"
        make_bill(self.repo, "ia", "2025-2026", "HB2")
        md = json.load(open(f"{d}/metadata.json"))
        md["subject"] = ["Taxation"]
        write(f"{d}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        for st in ("pa", "ia", "id", "wa"):
            r = self.build(st)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        by = lambda st, bill: {l["source"]: l for l in self.lines(st, "2025-2026", bill) if l["id"].endswith(":status")}
        pa, ia = by("pa", "HB1"), by("ia", "HB1")
        # PA tags: published, not collected (the map), so not "none"; where to get them is said
        self.assertEqual(pa["state_tags"]["status"], "not_collected")
        self.assertIn("topic", pa["state_tags"]["where_to_get_it"])
        self.assertTrue(pa["state_tags"]["state_note"].startswith("Published for: every bill (guess)."))  # coverage kept
        # IA summaries: collected for some bills, the state has them for every bill: not collected for this one
        self.assertEqual(ia["state_summary"]["status"], "not_collected")
        self.assertIn("EXPLANATION", ia["state_summary"]["where_to_get_it"])
        # IA tags: the map says we collect them, so an empty field is the bill's: none for this bill
        self.assertEqual(ia["state_tags"]["status"], "none_for_this_bill")
        self.assertIsNone(ia["state_tags"]["where_to_get_it"])
        # ID tags: "partly" because special sessions have none, not "we hold some": an empty field is the bill's
        idl = by("id", "HB1")["state_tags"]
        self.assertEqual(idl["status"], "none_for_this_bill")
        self.assertIn("special sessions have none", idl["state_note"])
        # WA tags: the map's coverage is "unsure", which isn't given as "Published for"
        wal = by("wa", "HB1")["state_tags"]
        self.assertEqual(wal["status"], "not_collected")
        self.assertNotIn("Published for", wal["state_note"] or "")
        self.assertIn("topicalindex", wal["state_note"])  # the quirk is kept
        # and a bill with the data still says have
        tags = [l for l in self.lines("ia", "2025-2026", "HB2") if l["source"] == "state_tags"]
        self.assertEqual([l["status"] for l in tags], ["have"])
        for st in ("pa", "ia", "id"):
            self.assertTrue(json.load(open(f"{self.out}/{st}.checks.json"))["ok"])

    def test_no_settings_never_says_a_filled_field_is_missing(self):
        # review finding 1: fl and az had "not_collected" titles and "none_for_this_bill" summaries next to a
        # metadata.json that has them
        make_bill(self.repo, "fl", "2027", "SB32")
        d = f"{self.repo}/country:us/state:fl/sessions/2027/bills/SB32"
        md = json.load(open(f"{d}/metadata.json"))
        md.update(subject=["Claims"], abstracts=[{"note": "summary", "abstract": "Relief of someone made up."}],
                  citations=[{"citation": "Chapter 2027-1", "publication": "Laws of Florida"}],
                  documents=[{"note": "Bill Analysis (Fiscal Policy)", "date": "", "links": [
                      {"url": "https://example.org/a.pdf", "media_type": "application/pdf"}]}])
        write(f"{d}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        r = self.build("fl")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        ls = self.lines("fl", "2027", "SB32")
        by = {}
        for l in ls:
            by.setdefault(l["source"], []).append(l)
            self.assertIn("state_settings_unchecked", self.codes(l))
        for src, want in (("state_title", "A made-up bill SB32"), ("state_summary", "Relief of someone made up.")):
            self.assertEqual([(l["status"], l["text"]) for l in by[src]], [("have", want)], src)
        self.assertEqual(by["state_summary"][0]["label"], "summary")  # labelled by its note
        self.assertEqual([(l["status"], l["items"]) for l in by["state_tags"]], [("have", ["Claims"])])
        # citations and documents aren't read without settings: their sources are unsure, never "none"
        for src in ("state_statutes", "fiscal_note", "committee_report"):
            self.assertEqual([l["status"] for l in by[src]], ["unsure"], src)
        self.assertIn("'citations' field has 1 entry", by["state_statutes"][0]["state_note"])
        self.assertIn("'Bill Analysis (Fiscal Policy)'", by["fiscal_note"][0]["state_note"])
        says = next(c["says"] for c in ls[0]["not_checked"] if c["code"] == "state_settings_unchecked")
        self.assertIn("title, subjects and abstracts are copied", says)
        self.assertTrue(json.load(open(f"{self.out}/fl.checks.json"))["ok"])

    def build_with(self, st, settings):
        """build.py with `settings` as the state's states.json entry (tests can't add a state to the real file)."""
        code = ("import runpy, sys, json; sys.path.insert(0, %r); import sessions; "
                "sessions.settings = lambda st: json.loads(%r); "
                "sys.argv = [%r, %r, '--repo', %r, '--out', %r]; runpy.run_path(sys.argv[0], run_name='__main__')"
                % (HERE, json.dumps(settings), f"{HERE}/build.py", st, self.repo, self.out))
        return subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)

    def test_a_rebuild_token_alone_is_no_settings(self):
        # review of #645, 2: {"pa": {"rebuild": ...}} counted as settings with no fields, so titles, tags and
        # summaries went false on every bill of a state with no settings
        self.assertEqual(sessions.settings_from({"pa": {"rebuild": "t1"}}, "pa"), {})
        self.assertEqual(sessions.settings_from({"pa": {"rebuild": {"*": "t1"}}}, "pa"), {})
        self.assertEqual(sessions.settings_from({"nj": {"rebuild": "t1", "fields": {}}}, "nj"), {"fields": {}})
        make_bill(self.repo, "pa", "2025-2026", "HB1")
        d = f"{self.repo}/country:us/state:pa/sessions/2025-2026/bills/HB1"
        md = json.load(open(f"{d}/metadata.json"))
        md.update(subject=["Taxation"], abstracts=[{"abstract": "Taxes things.", "note": ""}])  # a title, a subject, an abstract
        write(f"{d}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        self.assertEqual(self.build("pa").returncode, 0)
        before = self.lines("pa", "2025-2026", "HB1")
        shutil.rmtree(self.out)
        code = ("import runpy, sys; sys.path.insert(0, %r); import sessions; "
                "sessions.settings = lambda st: sessions.settings_from({st: {'rebuild': {'*': 't1', '2025-2026': 't2'}}}, st); "
                "sys.argv = [%r, 'pa', '--repo', %r, '--out', %r]; runpy.run_path(sys.argv[0], run_name='__main__')"
                % (HERE, f"{HERE}/build.py", self.repo, self.out))
        r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        after = self.lines("pa", "2025-2026", "HB1")
        self.assertEqual(after, before)  # the same lines as with no entry at all
        st = {l["source"]: l["status"] for l in after if l["id"].endswith(":status")}
        self.assertEqual([st.get(s, "have") for s in ("state_title", "state_tags", "state_summary")], ["have"] * 3)
        self.assertTrue(all("state_settings_unchecked" in self.codes(l) for l in after))

    def build_with_states(self, st, states):
        """Build st with sessions reading these states.json contents instead of the file's."""
        code = ("import runpy, sys; sys.path.insert(0, %r); import sessions; S = %r; "
                "sessions.settings = lambda st: sessions.settings_from(S, st); "
                "sessions.none_for_bill_types = lambda st: sessions.none_for_bill_types_from(S, st); "
                "sys.argv = [%r, %r, '--repo', %r, '--out', %r]; runpy.run_path(sys.argv[0], run_name='__main__')"
                % (HERE, states, f"{HERE}/build.py", st, self.repo, self.out))
        return subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)

    def test_none_for_bill_types(self):
        # Substance, 01-02: IA's simple and concurrent resolutions have no EXPLANATION (2025-2026: 0 of 91), but
        # the map row (coverage "every bill but ...") gave them not_collected, pointing at an EXPLANATION
        rule = {"source": "state_summary", "classification": ["resolution", "concurrent resolution"],
                "note": "Iowa's simple and concurrent resolutions have no EXPLANATION."}
        states = {"ia": {"rebuild": "t1", "none_for_bill_types": [rule]}}
        self.assertEqual(sessions.settings_from(states, "ia"), {})  # still no settings: fields read by their names
        self.assertEqual(sessions.none_for_bill_types_from(states, "ia"), [rule])
        kinds = {"HR1": ["resolution"], "SCR101": ["concurrent resolution"], "HJR1": ["joint resolution"], "HF1": ["bill"],
                 "HR2": ["resolution"], "HR3": ["resolution"], "HR4": "resolution", "HR5": [{"x": 1}, "resolution"]}
        for b, k in kinds.items():
            make_bill(self.repo, "ia", "2025-2026", b)
            d = f"{self.repo}/country:us/state:ia/sessions/2025-2026/bills/{b}"
            md = json.load(open(f"{d}/metadata.json"))
            md["classification"] = k
            if b == "HR2":  # a resolution that does have a summary keeps it
                md["abstracts"] = [{"abstract": "Honors someone.", "note": ""}]
            if b == "HR3":  # review of #709, 2: with no settings, a filled documents field made it "unsure"
                md["documents"] = [{"note": "Fiscal note 01/10/2027", "links": [{"url": "https://example.org/f.pdf"}]}]
            write(f"{d}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        r = self.build_with_states("ia", {"ia": {}})  # no rule, whatever the real states.json says (review of #709, 1)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        before = {b: self.lines("ia", "2025-2026", b) for b in kinds}
        shutil.rmtree(self.out)
        r = self.build_with_states("ia", states)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        after = {b: self.lines("ia", "2025-2026", b) for b in kinds}
        summary = lambda ls: [l for l in ls if l["source"] == "state_summary"]
        for b in ("HR1", "SCR101", "HR3", "HR4", "HR5"):  # HR4's classification is a lone string; HR5's holds a dict
            (l,) = summary(after[b])
            self.assertEqual((l["status"], l["where_to_get_it"]), ("none_for_this_bill", None))
            self.assertTrue(l["state_note"].startswith(rule["note"] + " Published for: every bill but"), l["state_note"])
            (was,) = summary(before[b])
            self.assertEqual(was["status"], "unsure" if b == "HR3" else "not_collected")
            if b != "HR3":
                self.assertIn("EXPLANATION", was["where_to_get_it"])
            unchecked = [c["says"] for c in l["not_checked"] if c["code"] == "state_settings_unchecked"]
            self.assertEqual(len(unchecked), 1)
            self.assertTrue(unchecked[0].endswith("comes from govbot's source map and from the state's rules by bill "
                                                  "type in states.json (none_for_bill_types), which decided this line."),
                            unchecked[0])
            self.assertNotIn("only from govbot's source map", unchecked[0])
            # every other line is the same as with no rule
            self.assertEqual([x for x in after[b] if x["source"] != "state_summary"],
                             [x for x in before[b] if x["source"] != "state_summary"])
        for b in ("HJR1", "HF1", "HR2"):  # not those types, or the bill has it: unchanged
            self.assertEqual(after[b], before[b], b)
        self.assertEqual([l["status"] for l in summary(after["HR2"])], ["have"])
        self.assertTrue(json.load(open(f"{self.out}/ia.checks.json"))["ok"])

    def test_none_for_bill_types_refuses_a_rule_it_cant_read(self):
        bad = [{"source": "state_summary", "classification": "resolution", "note": "x"},  # not a list
               {"source": "state_summary", "classification": [], "note": "x"},
               {"source": "state_summary", "classification": ["resolution"], "note": " "},
               {"source": "state_summary", "classification": ["resolution"], "note": "x", "why": "extra key"}]
        for r in bad:
            with self.assertRaises(ValueError, msg=r):
                sessions.none_for_bill_types_from({"ia": {"none_for_bill_types": [r]}}, "ia")
        with self.assertRaises(ValueError):  # not a list of rules
            sessions.none_for_bill_types_from({"ia": {"none_for_bill_types": {"source": "state_summary"}}}, "ia")
        two = {"source": "state_summary", "classification": ["resolution"], "note": "x"}
        for src in ("state_text", "pdf_text"):
            with self.assertRaisesRegex(ValueError, "can't name " + src):
                sessions.none_for_bill_types_from({"ia": {"none_for_bill_types": [{**two, "source": src}]}}, "ia")
        with self.assertRaisesRegex(ValueError, "two rules for one source"):
            sessions.none_for_bill_types_from({"ia": {"none_for_bill_types": [two, two]}}, "ia")
        self.assertEqual(sessions.none_for_bill_types_from({"ia": {}}, "ia"), [])
        make_bill(self.repo, "ia", "2025-2026", "HR1")
        commit_all(self.repo)
        r = self.build_with_states("ia", {"ia": {"none_for_bill_types": [{**two, "source": "summary"}]}})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("names a source that isn't one: summary", r.stderr)
        r = self.build_with_states("ia", {"ia": {"none_for_bill_types": [{**two, "classification": "resolution"}]}})
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("states.json ia: a none_for_bill_types rule is", r.stderr)
        self.assertNotIn("ia: states.json ia:", r.stderr)

    def test_every_none_for_bill_types_rule_in_states_json_builds(self):
        # review of #709, 1: a bad rule in the real file would stop the builder (and extract) every night
        states = json.load(open(f"{HERE}/states.json"))
        ruled = [st for st in states if not st.startswith("_") and states[st].get("none_for_bill_types")]
        for st in states:
            if not st.startswith("_"):
                sessions.none_for_bill_types_from(states, st)  # raises on a rule it can't read
        for st in ruled:
            make_bill(self.repo, st, "2025-2026", "HR1")
        if not ruled:
            return
        commit_all(self.repo)
        for st in ruled:
            r = self.build(st)
            self.assertEqual(r.returncode, 0, st + ": " + r.stdout + r.stderr)

    def test_summary_label_with_note_keeps_the_label_and_adds_the_note(self):
        """Sartaj's #634 nit: usa's summary was labelled only by its note, the version's stage ("Introduced in
        Senate"), which reads like a bill version. label_with_note gives "CRS summary (Introduced in Senate)", and
        the settings' note goes on every summary line. label_from_note alone is unchanged."""
        make_bill(self.repo, "usa", "119", "S5")
        d = f"{self.repo}/country:us/state:usa/sessions/119/bills/S5"
        md = json.load(open(f"{d}/metadata.json"))
        md["abstracts"] = [{"note": "Introduced in Senate", "abstract": "<p>Made up.</p>"},
                           {"note": "", "abstract": "<p>No stage.</p>"}]
        write(f"{d}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        for spec, want in (
                ({"label_with_note": True, "note": "HTML, as GovInfo gives it."},
                 [("CRS summary (Introduced in Senate)", "HTML, as GovInfo gives it."), ("CRS summary", "HTML, as GovInfo gives it.")]),
                ({"label_from_note": True}, [("Introduced in Senate", None), ("CRS summary", None)]),
                ({}, [("CRS summary", None), ("CRS summary", None)])):
            settings = {"checked_on": "119", "fields": {"abstracts": dict(source="state_summary", label="CRS summary", **spec)}}
            shutil.rmtree(self.out, ignore_errors=True)
            r = self.build_with("usa", settings)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            got = [(l["label"], l["state_note"]) for l in self.lines("usa", "119", "S5")
                   if l["source"] == "state_summary" and l["status"] == "have"]
            self.assertEqual(got, want, spec)

    def test_citations_with_settings_are_one_line_each_cite_once(self):
        make_bill(self.repo, "ny", "2025-2026", "A1001")
        make_bill(self.repo, "ny", "2025-2026", "A1002")
        make_bill(self.repo, "ny", "2025-2026", "A1003")
        d = f"{self.repo}/country:us/state:ny/sessions/2025-2026/bills"
        cite = lambda c, t="proposed": {"citation": c, "citation_type": t, "publication": "New York Laws"}
        for bill, cites in (("A1001", [cite("SOS § 410-X")] * 3 + [cite("SOS § 410-Y")]  # once per print
                                       + [{"citation": "Chapter 9", "citation_type": "chapter", "publication": "Session Laws"}]),
                            ("A1002", [cite("Chapter 12", "chapter")]),  # not a law it changes
                            ("A1003", [])):
            md = json.load(open(f"{d}/{bill}/metadata.json"))
            md["citations"] = cites
            write(f"{d}/{bill}/metadata.json", json.dumps(md))
        commit_all(self.repo)
        settings = {"checked_on": "2025-2026", "fields": {
            "title": {"source": "state_title", "label": "description"},
            "citations": {"source": "state_statutes", "label": "laws it amends", "types": ["proposed"]}}}
        r = self.build_with("ny", settings)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = {b: [(l["status"], l["items"], l["label"]) for l in self.lines("ny", "2025-2026", b) if l["source"] == "state_statutes"]
               for b in ("A1001", "A1002", "A1003")}
        self.assertEqual(got["A1001"], [("have", ["SOS § 410-X", "SOS § 410-Y"], "laws it amends")])
        one = next(l for l in self.lines("ny", "2025-2026", "A1001") if l["source"] == "state_statutes")
        self.assertEqual((one["id"], one["how"], one["read_from"]), ("state_statutes:citations", "copied", "data"))
        self.assertEqual(one["state_note"], "published in New York Laws")
        # no cite of the kept types: the map says we collect NY's cites, so the bill has none (not "not collected")
        for b in ("A1002", "A1003"):
            self.assertEqual([s for s, _, _ in got[b]], ["none_for_this_bill"], b)
        self.assertTrue(json.load(open(f"{self.out}/ny.checks.json"))["ok"])

    def test_check_on_its_own_refuses_in_one_line(self):
        make_bill(self.repo, "tx", "891", "HB1")
        make_bill(self.repo, "tx", TX_CHECKED, "HB7")
        commit_all(self.repo)
        os.makedirs(self.out)
        r = subprocess.run([sys.executable, "-I", f"{HERE}/check.py", "tx", "--repo", self.repo, "--out", self.out],
                           capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stderr.strip(), f"tx: the repo holds 2 sessions (891, {TX_CHECKED}): give --session")

    def test_no_source_map_text_prints_a_brace(self):
        """Substance's reviews of #713 (TN, OH) and #721 (WA, DE): a best_source with {bill} in it is printed as it
        is, since the builder fills no placeholders. Every jurisdiction's where_to_get_it and status-line notes,
        rendered from the real states.json and source_map.csv, hold no '{' or '}' but the ones known_braces.json
        lists word for word. A listed one no longer printed as listed (its row was fixed) is only a warning, so a
        PR that fixes a row never turns main red (review of #724, 1)."""
        b = builder()
        states = json.load(open(f"{HERE}/states.json"))
        with open(f"{HERE}/known_braces.json", encoding="utf-8") as f:
            known = json.load(f)
        with open(f"{HERE}/source_map.csv", encoding="utf-8") as f:
            all_rows = list(csv.DictReader(f))
        self.assertEqual(set(known) - {"_about"}, set(b.BRACE_FIELDS))
        jurisdictions = {r["state"] for r in all_rows} | {st for st in states if not st.startswith("_")}
        stale = []
        for st in sorted(jurisdictions):
            rows = {r["source"]: r for r in all_rows if r["state"] == st}
            for s in b.SOURCES:
                rows.setdefault(s, {"state": st, "source": s})
            cfg = sessions.settings_from(states, st)
            self.assertEqual(b.printed_braces(st, rows, cfg), [], f"{st}: write the real address or plain words")
            printed = {(f, s): t for f, s, t in b.printed_braces(st, rows, cfg, known={})}
            stale += [f"{field} {st} {s}" for field in b.BRACE_FIELDS for s, text in known[field].get(st, {}).items()
                      if printed.get((field, s)) != text]
        if stale:
            warnings.warn(f"known_braces.json: {len(stale)} entries no longer printed as listed (remove them): "
                          + ", ".join(stale))

    def test_printed_braces_on_made_up_rows(self):
        b = builder()
        tmpl = "https://example.org/bill?b={bill}"
        rows = {s: {"state": "xx", "source": s} for s in b.SOURCES}
        no = {"exists": "yes", "read_from": "html", "collected_now": "no", "best_source": tmpl}
        w = lambda *srcs: [("where_to_get_it", s, tmpl) for s in srcs]
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": no}, {}, known={}), w("fiscal_note"))
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": {**no, "best_source": "a stray }"}}, {}, known={}),
                         [("where_to_get_it", "fiscal_note", "a stray }")])
        yes = {**no, "collected_now": "yes"}  # none_for_this_bill: the best_source isn't printed
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": yes}, {}, known={}), [])
        quirk = {**yes, "state_quirk": "files at /docs/{id}.pdf"}  # the note is printed, as the status line's note
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": quirk}, {}, known={}),
                         [("state_note", "fiscal_note", "files at /docs/{id}.pdf")])
        cut = {"cut_from_text": [{"source": "state_summary", "items_source": "state_statutes", "versions": ".",
                                  "start": "a", "end": "b", "label": "x"}]}
        got = b.printed_braces("xx", {**rows, "state_summary": {**yes, "source": "state_summary"},
                                      "state_statutes": {**yes, "source": "state_statutes"}}, cut, known={})
        self.assertEqual(got, w("state_statutes", "state_summary"))  # rule_found_nothing prints it
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": no}, {},
                                          known={"where_to_get_it": {"fiscal_note": tmpl}}), [])
        self.assertEqual(b.printed_braces("xx", {**rows, "fiscal_note": no}, {},
                                          known={"where_to_get_it": {"fiscal_note": tmpl + " (e.g. HB1)"}}), w("fiscal_note"))

    def test_a_run_flags_a_brace_and_builds(self):
        """Review of #724, should-fix 1: at run time a brace is a check flag, not a stop: the data is right, and
        extract's nightly run of the jurisdiction goes on. CI's test above is the gate."""
        make_bill(self.repo, "tx", TX_CHECKED, "HB1")
        commit_all(self.repo)
        here = f"{self.tmp.name}/map"
        os.makedirs(here)
        shutil.copy(f"{HERE}/known_braces.json", here)
        with open(f"{HERE}/source_map.csv", encoding="utf-8") as f, open(f"{here}/source_map.csv", "w", encoding="utf-8") as g:
            for row in f:  # tx fiscal notes not collected, to be had at a URL template
                g.write("tx,fiscal_note,yes,fiscal_office,html,most,no,,https://example.org/fn?bill={bill},no,\n"
                        if row.startswith("tx,fiscal_note,") else row)
        code = ("import sys; sys.path.insert(0, %r); sys.argv = [%r, 'tx', '--repo', %r, '--out', %r]; import build; "
                "build.HERE = %r; build.main()" % (HERE, f"{HERE}/build.py", self.repo, self.out, here))
        r = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{self.out}/tx.checks.json") as f:
            c = json.load(f)
        self.assertTrue(c["ok"])
        self.assertIn("tx fiscal_note: the source map's where_to_get_it prints a literal brace (the builder fills no "
                      "placeholders): 'https://example.org/fn?bill={bill}'", c["flags"])
        fn = [l for l in self.lines("tx", TX_CHECKED, "HB1") if l["source"] == "fiscal_note"]
        self.assertEqual([l["where_to_get_it"] for l in fn], ["https://example.org/fn?bill={bill}"])

    def test_a_document_no_rule_matches_is_flagged_with_its_bills(self):
        """With settings, a document whose note no document rule matches has no line, and its source can say
        none_for_this_bill: check.py flags it by note, naming the bills. A rule that skips is a match; a state
        with no settings isn't flagged (its documents make its status lines 'unsure'); versions always get a line."""
        made_up(self.repo, "tx", TX_CHECKED, "HB1", documents=("Fiscal Note (Introduced)", "Bill Stage Summary", "Bill Stage Summary"))
        made_up(self.repo, "tx", TX_CHECKED, "HB2", documents=("Bill Stage Summary",),
                versions=["Introduced", "Some Stage Nobody Named"])
        made_up(self.repo, "tx", TX_CHECKED, "HB3", documents=("Analysis (Introduced)",))
        made_up(self.repo, "tx", TX_CHECKED, "AM1030246", documents=("AM1030246",))  # IL's appointments: one shape
        made_up(self.repo, "tx", TX_CHECKED, "AM1030332", documents=("AM1030332",))
        made_up(self.repo, "tx", TX_CHECKED, "HB4", documents=("A Lonely Note",) + tuple(f"Kind {x}" for x in "ABCDEF"))
        made_up(self.repo, "fl", "2025", "HB1", documents=("Anything",))
        commit_all(self.repo)
        r = self.build("tx")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)  # a flag, not a failure
        c = json.load(open(f"{self.out}/tx.checks.json"))
        self.assertTrue(c["ok"])
        self.assertEqual(list(c["documents_no_rule"])[:3], ["Bill Stage Summary", "AM#", "A Lonely Note"])  # most first
        self.assertEqual(c["documents_no_rule"]["AM#"], {"count": 2, "notes": ["AM1030246", "AM1030332"], "bills": 2,
                                                         "first": ["AM1030246", "AM1030332"]})
        self.assertEqual(c["documents_no_rule"]["Bill Stage Summary"],
                         {"count": 3, "notes": ["Bill Stage Summary"], "bills": 2, "first": ["HB1", "HB2"]})
        self.assertIn("tx: 1 document with the note 'A Lonely Note' in 1 bill (e.g. HB4) matches no document rule in "
                      "states.json: it has no line", c["flags"])
        # past 5 notes, the rest are named in the flag itself (extract's run deletes checks.json)
        self.assertIn("tx: 4 more document notes match no document rule in states.json, so their documents have no "
                      "line: 'Kind C' (1, e.g. HB4); 'Kind D' (1, e.g. HB4); 'Kind E' (1, e.g. HB4); 'Kind F' (1, e.g. HB4)",
                      c["flags"])
        self.assertIn("tx: 3 documents with the note 'Bill Stage Summary' in 2 bills (e.g. HB1, HB2) match no document "
                      "rule in states.json: they have no line", c["flags"])
        self.assertIn("tx: 2 documents with the note 'AM1030246' and 1 more like it in 2 bills (e.g. AM1030246, AM1030332) "
                      "match no document rule in states.json: they have no line", c["flags"])
        self.assertIn("FLAG: tx: 3 documents with the note 'Bill Stage Summary'", r.stdout)
        # each flag's kind, without its counts or examples: what extract keeps a night by
        self.assertEqual(len(c["flag_kinds"]), len(c["flags"]))
        self.assertEqual([k for k in c["flag_kinds"] if k.startswith("documents_no_rule")],
                         ["documents_no_rule:Bill Stage Summary", "documents_no_rule:AM#", "documents_no_rule:A Lonely Note",
                          "documents_no_rule:Kind A", "documents_no_rule:Kind B", "documents_no_rule_more"])
        hb2 = self.lines("tx", TX_CHECKED, "HB2")
        self.assertEqual(len([l for l in hb2 if l["source"] in ("state_text", "pdf_text") and l["version"]]), 2)
        skip = {"document_sources": [{"match": "^Bill Stage", "skip": True}]}
        import check
        self.assertEqual(check.documents_no_rule(skip, f"{self.repo}/country:us/state:tx/sessions/{TX_CHECKED}/bills",
                                                 ["HB1", "HB2", "HB3"]),
                         {"Analysis (Introduced)": {"count": 1, "notes": ["Analysis (Introduced)"], "bills": ["HB3"]},
                          "Fiscal Note (Introduced)": {"count": 1, "notes": ["Fiscal Note (Introduced)"], "bills": ["HB1"]}})
        self.assertEqual(check.documents_no_rule({}, f"{self.repo}/country:us/state:tx/sessions/{TX_CHECKED}/bills", ["HB1"]), {})
        r = self.build("fl", out=f"{self.tmp.name}/fl")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(json.load(open(f"{self.tmp.name}/fl/fl.checks.json"))["documents_no_rule"], {})

    def test_a_session_other_than_the_one_checked(self):
        make_bill(self.repo, "tx", "891", "HB1")
        commit_all(self.repo)
        r = self.build("tx")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        ls = {l["id"]: l for l in self.lines("tx", "891", "HB1")}
        # made by a setting (TX's title field): says the settings were checked on another session
        says = next(c["says"] for c in ls["state_title:title"]["not_checked"] if c["code"] == "settings_checked_on_other_session")
        self.assertIn(f"its {TX_CHECKED} session, not on this one (891)", says)
        # from the source map alone (no setting looked): no such note
        plain = [l for l in ls.values() if "bill_not_checked" in self.codes(l)]
        self.assertTrue(plain)
        for l in plain:
            self.assertNotIn("settings_checked_on_other_session", self.codes(l), l["id"])
        self.assertEqual(json.load(open(f"{self.out}/tx.stats.json"))["settings"], "settings_checked_on_other_session")

    def test_the_session_the_settings_were_checked_on_says_nothing_extra(self):
        make_bill(self.repo, "tx", TX_CHECKED, "HB1")
        commit_all(self.repo)
        r = self.build("tx")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for l in self.lines("tx", TX_CHECKED, "HB1"):
            self.assertFalse(self.codes(l) & {"settings_checked_on_other_session", "state_settings_unchecked"}, l)

    def test_a_repo_with_several_sessions(self):
        make_bill(self.repo, "tx", "891", "HB1")
        make_bill(self.repo, "tx", TX_CHECKED, "HB7")
        commit_all(self.repo)
        r = self.build("tx")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"holds 2 sessions (891, {TX_CHECKED}): give --session", r.stderr)
        for sess, bill in (("891", "HB1"), (TX_CHECKED, "HB7")):
            out = f"{self.out}-{sess}"
            r = self.build("tx", "--session", sess, out=out)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertEqual(os.listdir(f"{out}/tx"), [sess])
            self.assertTrue(self.lines("tx", sess, bill, out=out))
        r = self.build("tx", "--session", "999")
        self.assertIn("has no country:us/state:tx/sessions/999/bills (it holds: 891, " + TX_CHECKED, r.stderr)

    def test_lean_moves_every_session(self):
        make_bill(self.repo, "tx", "891", "HB1")
        make_bill(self.repo, "tx", TX_CHECKED, "HB7")
        commit_all(self.repo)
        r = subprocess.run([sys.executable, "-I", f"{HERE}/lean.py", "tx", "--repo", self.repo,
                            "--files-branch", "lf", "--main-branch", "lm"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        got = json.loads(r.stdout)
        self.assertEqual((got["sessions"], got["bills"], got["moved"]), (["891", TX_CHECKED], 2, 4))
        self.assertFalse([p for p in git(self.repo, "ls-tree", "-r", "--name-only", "lm").splitlines() if "/files/" in p])
        r = subprocess.run([sys.executable, "-I", f"{HERE}/lean.py", "tx", "--repo", self.repo, "--readme-onto", "lf",
                            "--readme-branch", "lr", "--github", "o/r"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)
        readme = git(self.repo, "show", "lr:README.md")
        self.assertIn("`country:us/state:{state}/sessions/{session}/bills/{bill id}/files/`", readme)

    def test_an_earlier_scrape_only_for_its_own_session(self):
        # IL's earlier scrape is a raw commit of the 104th: another session never reads it (no --raw needed).
        il = json.load(open(f"{HERE}/states.json"))["il"]
        self.assertEqual(il["earlier_scrape"]["session"], "104th")
        make_bill(self.repo, "il", "103rd", "HB1")
        commit_all(self.repo)
        r = self.build("il", "--raw", f"{self.tmp.name}/no-raw-repos-here")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse([l for l in self.lines("il", "103rd", "HB1") if l["how"] == "earlier_scrape"])



def pdf(url):
    return {"url": url, "media_type": "application/pdf"}


def made_up(repo, st, sess, bill, versions=(), documents=(), texts=None, html=(), **fields):
    """A bill for the new-repo settings: versions and documents by note (links to example.org). texts: {note: text}
    for the versions whose text govbot holds (the original and its extracted text under the extract step's names);
    the versions named in html are HTML pages, the rest PDFs."""
    d = f"{repo}/country:us/state:{st}/sessions/{sess}/bills/{bill}"
    os.makedirs(f"{d}/files")
    page = lambda u: {"url": u, "media_type": "text/html"}
    vs = [{"note": n, "date": "2027-01-10", "links": [(page if n in html else pdf)(f"https://example.org/{bill}/v{i}." + ("htm" if n in html else "pdf"))]}
          for i, n in enumerate(versions)]
    ds = [{"note": n, "date": "2027-01-10", "links": [pdf(f"https://example.org/{bill}/d{i}.pdf")]} for i, n in enumerate(documents)]
    md = {"identifier": bill, "title": f"A made-up bill {bill}", "subject": [], "abstracts": [], "versions": vs, "documents": ds}
    md.update(fields)
    write(f"{d}/metadata.json", json.dumps(md))
    for v in vs:
        if v["note"] in (texts or {}):
            ext = "html" if v["note"] in html else "pdf"
            b = builder()
            fn = b.safe_filename(v["links"][0]["url"], v["note"], ext)
            write(f"{d}/files/{fn}", f"<html><body>{texts[v['note']]}</body></html>" if ext == "html" else PDF)
            write(f"{d}/files/{b.text_name(fn, ext)}", TEXT.split("=" * 80)[0] + "=" * 80 + "\n\n" + texts[v["note"]] + "\n")


def builder():
    """build.py as a module, for its file names (it reads sys.argv when imported: give it one with no options)."""
    if "build" not in sys.modules:
        argv, sys.argv = sys.argv, ["build.py"]
        try:
            import build  # noqa: F401
        finally:
            sys.argv = argv
    return sys.modules["build"]


OR_SUMMARY = ("measure summary (not the plain-language Digest, which is a separate line when collected; the text keeps "
              "Oregon's HTML tags: words inside [<i>...</i>] are deleted, words inside <b>...</b> are new)")


class NewRepoSettings(unittest.TestCase):
    """The settings for the jurisdictions whose 2027 repos weren't built yet (ND, VT, GA, ID, OR, MD, WV, AL, LA),
    each rule on a made-up bill, with the real states.json."""
    setUp, tearDown, build, lines = AnyRepo.setUp, AnyRepo.tearDown, AnyRepo.build, AnyRepo.lines

    def run_one(self, st, sess, bill, **kw):
        made_up(self.repo, st, sess, bill, **kw)
        commit_all(self.repo)
        r = self.build(st)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(json.load(open(f"{self.out}/{st}.checks.json"))["ok"])
        ls = self.lines(st, sess, bill)
        by = lambda src: [(l["status"], l["label"]) for l in ls if l["source"] == src]
        return ls, by

    def test_nd_short_title_amendments_and_bill_versions_filed_as_documents(self):
        ls, by = self.run_one(
            "nd", "69", "HB1001", versions=["INTRODUCED"],
            abstracts=[{"note": "summary", "abstract": "Relating to salaries of the governor."}],
            documents=["Adopted by the House Appropriations Committee",
                       "Prepared by the Legislative Council staff for Senate Chamber",
                       "HOUSE BILL NO. 1001 with Senate Amendments"])
        self.assertEqual(by("state_summary"), [("not_published", None)])  # abstracts isn't a summary
        short = next(l for l in ls if l["id"] == "state_title:abstracts:0")
        self.assertEqual(short["text"], "Relating to salaries of the governor.")
        self.assertIn("state_mislabels", {c["code"] for c in short["caveats"]})
        self.assertEqual([s for s, _ in by("amendment_text")], ["link_only", "link_only"])
        self.assertIn(("link_only", "HOUSE BILL NO. 1001 with Senate Amendments"), by("pdf_text"))

    def test_vt_act_summary_and_proposals_of_amendment(self):
        ls, by = self.run_one(
            "vt", "2025-2026", "H1",
            versions=["As IntroducedOpens in a new window", "Act SummaryOpens in a new window",
                      "Senate Proposal of Amendment (OfficialOpens in a new window)"],
            texts={"Act SummaryOpens in a new window": "This act amends statutes related to the State Ethics Commission. " * 4,
                   "Senate Proposal of Amendment (OfficialOpens in a new window)": "The Senate proposes to the House to amend the bill. " * 4},
            documents=["Witness List", "Committee Meetings", "Conference Committee Members"])
        self.assertEqual(by("state_summary"), [("have", "Act SummaryOpens in a new window")])
        self.assertEqual([s for s, _ in by("amendment_text")], ["have"])
        # the list pages get no line: no document rule files them (a document skip rule works the same as none)
        self.assertEqual(by("committee_report"), [("not_collected", None)])
        self.assertEqual([s for s, _ in by("pdf_text")], ["link_only"])

    def test_vt_a_bill_with_no_proposal_of_amendment_says_amendments_not_collected(self):
        # its own chamber's committee amendments are only in the journals, so "none for this bill" would be false
        ls, by = self.run_one("vt", "2025-2026", "H118", versions=["As IntroducedOpens in a new window"])
        self.assertEqual(by("amendment_text"), [("not_collected", None)])

    def test_vt_weekend_adjournment_resolutions_are_an_expected_repeat(self):
        text = ("Joint resolution relating to weekend adjournment on January %d, 2027. Resolved by the Senate and House "
                "of Representatives: that when the two Houses adjourn on Friday, they adjourn to Tuesday next.")
        for n in range(1, 6):
            made_up(self.repo, "vt", "2025-2026", f"JRS{n}", versions=["As Introduced"], texts={"As Introduced": text % n})
        commit_all(self.repo)
        self.assertEqual(self.build("vt").returncode, 0)
        c = json.load(open(f"{self.out}/vt.checks.json"))
        self.assertFalse([f for f in c["flags"] if "the same text in" in f], c["flags"])
        self.assertEqual([(e["groups"], e["bills"]) for e in c["repeated_texts"]["expected"]], [(1, 5)])

    def test_repeated_texts_past_five_are_named_in_their_flag(self):
        """Review of #727 at 11a243a, 5: the flag for the texts past the first five named checks.json's
        repeated_texts, which extract's run deletes: it names them itself."""
        words = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot"]
        for w in words:
            for n in range(1, 6):
                made_up(self.repo, "vt", "2025-2026", f"JRS{w}{n}", versions=["As Introduced"],
                        texts={"As Introduced": f"A made-up resolution about {w}, the same in every bill of its kind. " * 3})
        commit_all(self.repo)
        self.assertEqual(self.build("vt").returncode, 0)
        c = json.load(open(f"{self.out}/vt.checks.json"))
        more = [f for f in c["flags"] if "more text" in f]
        self.assertEqual(len(more), 1, c["flags"])
        self.assertNotIn("see repeated_texts", more[0])
        self.assertRegex(more[0], r"^vt: 1 more text repeated in 5\+ bills: 'A made-up resolution about \w+, [^']*' "
                                  r"\(5 bills\)$")
        self.assertEqual(c["flag_kinds"][c["flags"].index(more[0])], "repeated_texts_more")

    def test_ga_long_title_code_titles_and_versions_sorted(self):
        ls, by = self.run_one(
            "ga", "2025_26", "HB1020", subject=["LABOR AND INDUSTRIAL RELATIONS"],
            abstracts=[{"note": "description", "abstract": "A BILL to be entitled an Act to amend Title 34 ..."}],
            versions=["LC 56 0573", "LC 56 0573S/hcs", "Fiscal Note", "LC 56 0476 Auditor's Certification",
                      "Local Ad", "Sen Floor Amend 1 AM 49 0318", "SFA to HB 1020", "SCSFA to HB 1020", "HB 1020/SFA"])
        self.assertEqual(by("state_summary"), [("not_published", None)])
        self.assertIn(("have", "long title ('A BILL to be entitled an Act ...'; OpenStates labels it 'description', but it is not a summary)"),
                      by("state_title"))
        self.assertEqual(by("state_tags"), [("have", "Georgia Code titles (the names of the Official Code of Georgia titles the bill touches, not topics)")])
        self.assertEqual([l for _, l in by("fiscal_note")], ["Fiscal Note", "LC 56 0476 Auditor's Certification"])
        self.assertEqual([l for _, l in by("amendment_text")], ["Sen Floor Amend 1 AM 49 0318", "SFA to HB 1020", "HB 1020/SFA"])
        # SCSFA is the Senate committee substitute as floor amended: a whole text of the bill; no Local Ad line
        self.assertEqual([l for _, l in by("pdf_text")], ["LC 56 0573", "LC 56 0573S/hcs", "SCSFA to HB 1020"])
        self.assertEqual(by("state_statutes"), [("not_collected", None)])  # Acts of Georgia numbers aren't statutes

    def test_id_amendments_and_the_statement_of_purpose(self):
        ls, by = self.run_one(
            "id", "2026", "H0494", versions=["Bill Text", "Amendment", "Engrossment 1"],
            other_titles=[{"note": "short title", "title": "Background checks, hlth and welfare"}],
            subject=["HEALTH"], documents=["Statement of Purpose / Fiscal Note", "Legislative Co-sponsors"])  # co-sponsors: no line, with or without the skip rule
        self.assertEqual([l for _, l in by("amendment_text")], ["Amendment"])
        self.assertEqual([l for _, l in by("pdf_text")], ["Bill Text", "Engrossment 1"])
        self.assertEqual(by("sponsor_statement"), [("link_only", "Statement of Purpose / Fiscal Note")])
        self.assertEqual([s for s, _ in by("fiscal_note")], ["link_only"])  # inside the same PDF
        self.assertEqual(next(l for l in ls if l["source"] == "fiscal_note")["written_by"], "sponsor")
        self.assertIn(("have", "short title"), by("state_title"))

    def test_or_amendments_minority_report_and_proposed_amendments(self):
        ls, by = self.run_one(
            "or", "2026R1", "HB4004",
            abstracts=[{"note": "summary", "abstract": "Requires the Oregon Health Authority to study health care."}],
            versions=["Introduced", "House Amendments to Introduced", "HJUD Amendment -1", "Minority Report A-Engrossed",
                      "House Minority Amendments to Introduced"],
            documents=["2026-02-10 Proposed Amendment -2"])
        self.assertEqual([l for _, l in by("amendment_text")],
                         ["House Amendments to Introduced", "HJUD Amendment -1", "House Minority Amendments to Introduced",
                          "2026-02-10 Proposed Amendment -2"])
        self.assertEqual([l for _, l in by("pdf_text")], ["Introduced", "Minority Report A-Engrossed"])
        # a scrape by upstream's scraper: the summary only, no digest
        self.assertEqual(by("state_summary"), [("have", OR_SUMMARY)])

    def test_or_digest_is_its_own_summary_line(self):
        # the patched scraper (fix/or-digest): the cleaned summary first, then the plain-language Digest
        ls, by = self.run_one(
            "or", "2026R1", "SJR203", versions=["Introduced"],
            abstracts=[{"note": "summary", "abstract": "Proposes an amendment to the Oregon Constitution [<i>providing ...</i>]."},
                       {"note": "digest", "abstract": "Amends the Constitution to say that there is a right to be free "
                                                      "from enforcement of the law by secret police."}])
        self.assertEqual(by("state_summary"), [("have", OR_SUMMARY), ("have", "Digest (Oregon's plain-language summary)")])
        digest = next(l for l in ls if l["id"] == "state_summary:abstracts:1")
        self.assertTrue(digest["text"].startswith("Amends the Constitution"))
        self.assertNotIn("state_mislabels", {c["code"] for c in digest["caveats"]})
        flags = json.load(open(f"{self.out}/or.checks.json"))["flags"]
        self.assertFalse([f for f in flags if "abstracts with the note" in f], flags)  # 'digest' is named, so it has a line

    def test_md_racial_equity_note_fiscal_notes_and_no_committee_report(self):
        ls, by = self.run_one(
            "md", "2026", "HB0012", subject=["Education"],
            versions=["First - Higher Education - Something", "Racial Equity Impact Note"],
            documents=["Fiscal and Policy Note (Revised)", "Attorney General's Review Letter"])  # the AG letter: no line, with or without its skip rule
        self.assertEqual([l for _, l in by("fiscal_note")], ["Fiscal and Policy Note (Revised)"])  # no equity note
        self.assertEqual([l for _, l in by("pdf_text")], ["First - Higher Education - Something"])
        self.assertEqual(by("committee_report"), [("not_collected", None)])
        self.assertEqual(by("state_tags"), [("have", "subjects (subject index)")])

    def test_wv_amendments_roll_calls_left_out_and_the_note_cut(self):
        page = ("skip navigation MENUS A BILL to amend and reenact §21-6-2 of the Code. Be it enacted ... "
                "NOTE: The purpose of this bill is to clarify youth apprenticeships.Strike-throughs indicate language "
                "that would be stricken. Bill Status  | Bill Tracking")
        ls, by = self.run_one(
            "wv", "2026", "HB4005",
            versions=["Introduced Version", "hb4005 s gov am _1 2-27 adopted.htm", "Motion for previous question adopted (Roll No. 705)"],
            texts={"Introduced Version": page}, html={"Introduced Version"}, subject=["Labor"])
        cut = [l for l in ls if l["source"] == "state_summary"]
        self.assertEqual([(l["status"], l["how"]) for l in cut], [("have", "cut_from_text")])
        self.assertEqual(cut[0]["text"], "The purpose of this bill is to clarify youth apprenticeships.")
        self.assertEqual([l for _, l in by("amendment_text")], ["hb4005 s gov am _1 2-27 adopted.htm"])
        self.assertFalse([l for l in ls if "Roll No" in (l["label"] or "")])
        text = next(l for l in ls if l["source"] == "state_text")  # the HTML page's own text, with the site's menus
        self.assertIn("page_text_mixed_in", {c["code"] for c in text["caveats"]})

    def test_wv_a_text_without_the_note_says_the_pattern_found_nothing(self):
        ls, by = self.run_one("wv", "2026", "HR6", versions=["Introduced Version"],
                              texts={"Introduced Version": "skip navigation A RESOLUTION honoring someone. " * 5})
        self.assertEqual([s for s, _ in by("state_summary")], ["rule_found_nothing"])

    def test_al_subject_amendments_substitutes_and_fiscal_notes(self):
        ls, by = self.run_one(
            "al", "2026rs", "HB148", subject=["Authorities"],
            abstracts=[{"note": "full subject", "abstract": "Authorities, Boards, & Commissions"}],
            versions=["Introduced", "Judiciary 1st Substitute", "Reported Out of Committee House of Origin",
                      "Reported Out of Committee Second House", "Senate Concurs in Conference Committee Report",
                      "Judiciary 1st Amendment to 1st Substitute", "Orr motion to Adopt - Adopted Roll Call 1246", "Enrolled",
                      "Act 2026-559", ""],
            texts={"Orr motion to Adopt - Adopted Roll Call 1246": "JUDICIARY SUBSTITUTE TO HB148 OFFERED BY ... " * 4},
            documents=["Fiscal Note: Introduced", "Budget Isolation Resolution: x"])  # the BIR: no line, with or without its skip rule
        tags = [l for l in ls if l["source"] == "state_tags"]
        self.assertEqual([(l["status"], l["items"]) for l in tags], [("have", ["Authorities"])])  # the abstract isn't read
        self.assertEqual(by("state_summary"), [("not_collected", None)])
        # an amendment to a substitute is an amendment; a motion's label doesn't say whether its PDF is an amendment or a
        # substitute: filed as an amendment, with a note saying it may be a substitute
        self.assertEqual([l for _, l in by("amendment_text")],
                         ["Judiciary 1st Amendment to 1st Substitute", "Orr motion to Adopt - Adopted Roll Call 1246"])
        motion = next(l for l in ls if l["label"] == "Orr motion to Adopt - Adopted Roll Call 1246")
        self.assertIn("may hold a whole substitute", motion["state_note"])
        # substitutes are whole texts of the bill; an empty note isn't an amendment
        self.assertEqual([l for _, l in by("pdf_text")],
                         ["Introduced", "Judiciary 1st Substitute", "Reported Out of Committee House of Origin",
                          "Reported Out of Committee Second House", "Senate Concurs in Conference Committee Report", "Enrolled",
                          "Act 2026-559", ""])
        self.assertEqual(by("fiscal_note"), [("link_only", "Fiscal Note: Introduced")])

    def test_la_amendments_digests_and_amendment_summaries(self):
        ls, by = self.run_one(
            "la", "2026", "HB1017",
            versions=["HB1017 Original", "House Committee Amendment, #3890, COM, Draft",
                      "Conference Committee Report, #6194, House Adopted, Senate Adopted", "HB1017 Act 883"],
            documents=["Digest of HB1017 Original", "Resume Digest for HB1017", "Senate Green Sheet Digest for HB1017",
                       "Summary of Senate Amendments to HB1017", "Digest of CCRHB1017 4267 6194, Proposed"])
        self.assertEqual([l for _, l in by("amendment_text")],
                         ["House Committee Amendment, #3890, COM, Draft", "Conference Committee Report, #6194, House Adopted, Senate Adopted"])
        self.assertEqual([l for _, l in by("pdf_text")], ["HB1017 Original", "HB1017 Act 883"])
        self.assertEqual([l for _, l in by("state_summary")],
                         ["Digest of HB1017 Original", "Resume Digest for HB1017", "Senate Green Sheet Digest for HB1017"])
        self.assertEqual([l for _, l in by("amendment_summary")],
                         ["Summary of Senate Amendments to HB1017", "Digest of CCRHB1017 4267 6194, Proposed"])


class ForExtract(unittest.TestCase):
    """The options govbot extract's run uses: --files-root, --bills, --carry-over, --made-by."""
    MADE_BY = "govbot substance builder 0123456789ab (run https://github.com/o/r/actions/runs/1)"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = self.tmp.name
        self.repo, self.froot = f"{t}/repo", f"{t}/files-root"
        self.base = f"country:us/state:tx/sessions/{TX_CHECKED}/bills"
        for b in ("HB1", "HB2"):
            make_bill(self.froot, "tx", TX_CHECKED, b)  # the originals, as the files branch has them
            os.makedirs(f"{self.repo}/{self.base}/{b}")  # main: the bill without files/
            os.replace(f"{self.froot}/{self.base}/{b}/metadata.json", f"{self.repo}/{self.base}/{b}/metadata.json")
        commit_all(self.repo)

    def tearDown(self):
        self.tmp.cleanup()

    def build(self, out, *more):
        return subprocess.run([sys.executable, "-I", f"{HERE}/build.py", "tx", "--repo", self.repo, "--out", out,
                               "--originals-on", "files", "--files-root", self.froot, "--made-by", self.MADE_BY, *more],
                              capture_output=True, text=True)

    def test_originals_read_from_the_files_root(self):
        r = self.build(f"{self.tmp.name}/out")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{self.tmp.name}/out/tx/{TX_CHECKED}/HB1/substance.jsonl") as f:
            ls = [json.loads(x) for x in f]
        text = [l for l in ls if l["how"] == "extracted"]
        self.assertEqual(len(text), 1)
        self.assertEqual(text[0]["original"]["branch"], "files")
        self.assertEqual({l["made_by"] for l in ls}, {self.MADE_BY})
        checks = json.load(open(f"{self.tmp.name}/out/tx.checks.json"))
        self.assertTrue(checks["ok"])
        self.assertEqual(checks["originals"]["rehashed"], 2)
        # without the files root, the originals aren't in the repo: no text is read
        r = subprocess.run([sys.executable, "-I", f"{HERE}/build.py", "tx", "--repo", self.repo, "--out",
                            f"{self.tmp.name}/out2", "--made-by", self.MADE_BY], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{self.tmp.name}/out2/tx/{TX_CHECKED}/HB1/substance.jsonl") as f:
            self.assertFalse([l for l in map(json.loads, f) if l["how"] == "extracted"])

    def test_a_large_pdf_read_the_light_way_carries_a_caveat(self):
        # extract's header line for a PDF over its full-read limit (pdf_extractor.large_header_line): the gap
        # must show in substance.jsonl, not only in the text file
        large = ("Large Document: 412 pages, 9876543 bytes -- over govbot's full-read limit (300 pages or 20000000 "
                 "bytes): text read page by page with one tool; not checked for struck-through (deleted) words.\n")
        write(f"{self.froot}/{self.base}/HB1/files/HB1_Introduced_extracted.txt",
              TEXT.replace("\n\n" + "=" * 80, "\n" + large + "\n" + "=" * 80, 1))
        r = self.build(f"{self.tmp.name}/out")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = {}
        for b in ("HB1", "HB2"):
            with open(f"{self.tmp.name}/out/tx/{TX_CHECKED}/{b}/substance.jsonl") as f:
                text = [l for l in map(json.loads, f) if l["how"] == "extracted"]
            self.assertEqual(len(text), 1)
            got[b] = {c["code"]: c for c in text[0]["caveats"]}
        self.assertEqual(got["HB1"]["large_pdf"]["count"], 412)
        self.assertIn("not checked for struck-through (deleted) words", got["HB1"]["large_pdf"]["says"])
        self.assertIn("from_pdf", got["HB1"])
        self.assertNotIn("large_pdf", got["HB2"])
        self.assertTrue(json.load(open(f"{self.tmp.name}/out/tx.checks.json"))["ok"])

    def test_a_missing_files_root_is_refused(self):
        # review finding 2: held texts would silently become "link only"
        r = subprocess.run([sys.executable, "-I", f"{HERE}/build.py", "tx", "--repo", self.repo, "--out",
                            f"{self.tmp.name}/out", "--originals-on", "files", "--files-root", f"{self.tmp.name}/nowhere",
                            "--made-by", self.MADE_BY], capture_output=True, text=True)
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("--files-root", r.stderr)
        self.assertIn("doesn't exist", r.stderr)
        shutil.rmtree(f"{self.froot}/{self.base}/HB2")  # one bill's originals weren't put there
        r = self.build(f"{self.tmp.name}/out2")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"HB2: no {self.froot}/{self.base}/HB2/files under --files-root", r.stderr)

    def test_an_original_the_current_lines_name_must_be_under_the_files_root(self):
        out1 = f"{self.tmp.name}/out1"
        self.assertEqual(self.build(out1).returncode, 0)
        shutil.copy(f"{out1}/tx/{TX_CHECKED}/HB1/substance.jsonl", f"{self.repo}/{self.base}/HB1/substance.jsonl")
        os.remove(f"{self.froot}/{self.base}/HB1/files/HB1_Introduced.pdf")  # a fetch that got nothing
        os.remove(f"{self.froot}/{self.base}/HB1/files/HB1_Introduced_extracted.txt")
        r = self.build(f"{self.tmp.name}/out2", "--carry-over")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"file(s) its substance.jsonl names on files aren't under --files-root "
                      f"(e.g. {self.base}/HB1/files/HB1_Introduced.pdf)", r.stderr)
        # review 2: only the extracted text missing (the line would become tried_failed)
        write(f"{self.froot}/{self.base}/HB1/files/HB1_Introduced.pdf", PDF)
        r = self.build(f"{self.tmp.name}/out3", "--carry-over")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn(f"(e.g. {self.base}/HB1/files/HB1_Introduced_extracted.txt)", r.stderr)
        write(f"{self.froot}/{self.base}/HB1/files/HB1_Introduced_extracted.txt", TEXT)
        self.assertEqual(self.build(f"{self.tmp.name}/out4", "--carry-over").returncode, 0)

    def test_an_empty_bills_list_is_refused_in_one_line(self):
        names = f"{self.tmp.name}/bills.txt"
        write(names, "\n")
        r = self.build(f"{self.tmp.name}/out", "--bills", names)
        self.assertNotEqual(r.returncode, 0)
        self.assertNotIn("Traceback", r.stderr)
        self.assertIn("names no bills: nothing to build", r.stderr)
        write(names, "hb1\n")
        r = self.build(f"{self.tmp.name}/out", "--bills", names)
        self.assertIn("hb1 (did you mean HB1? names match exactly)", r.stderr)

    def test_only_the_bills_named(self):
        names = f"{self.tmp.name}/bills.txt"
        write(names, "HB2\n")
        r = self.build(f"{self.tmp.name}/out", "--bills", names)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(os.listdir(f"{self.tmp.name}/out/tx/{TX_CHECKED}"), ["HB2"])
        write(names, "HB2\nHB9\n")
        r = self.build(f"{self.tmp.name}/out3", "--bills", names)
        self.assertIn("--bills names bills the session doesn't have: HB9", r.stderr)

    def test_made_by_must_say_what_made_it(self):
        r = subprocess.run([sys.executable, "-I", f"{HERE}/build.py", "tx", "--repo", self.repo, "--out",
                            f"{self.tmp.name}/out", "--made-by", "someone"], capture_output=True, text=True)
        self.assertIn("--made-by must start with", r.stderr)

    def test_the_fetched_documents_lines_are_carried_over_byte_for_byte(self):
        bill = f"{self.repo}/{self.base}/HB1"
        md = json.load(open(f"{bill}/metadata.json"))
        md["documents"] = [
            {"note": "Analysis (Introduced)", "date": "", "links": [{"url": "https://example.org/a.html", "media_type": "text/html"}]},
            {"note": "Fiscal Note (Introduced)", "date": "", "links": [{"url": "https://example.org/f.html", "media_type": "text/html"}]},
            {"note": "Witness List (House)", "date": "", "links": [{"url": "https://example.org/w.html", "media_type": "text/html"}]},
            {"note": "Fiscal Note (Engrossed)", "date": "", "links": [{"url": "https://example.org/g.html", "media_type": "text/html"}]}]
        write(f"{bill}/metadata.json", json.dumps(md))
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-qam", "documents")
        # the archive fetch: the analysis came back, one fiscal note is gone (404), the other an error; the
        # witness list wasn't tried
        body = b"<html><body><p>The bill analysis, in words of its own.</p></body></html>"
        sha = hashlib.sha256(body).hexdigest()
        fetch = f"{self.tmp.name}/fetched"
        os.makedirs(f"{fetch}/blobs")
        write(f"{fetch}/blobs/{sha}", body)
        rec = lambda url, **kw: json.dumps({"bill_dir": f"{self.base}/HB1", "url": url, "at": "2026-12-08T04:00:00Z",
                                            "http": None, "content_type": "text/html", **kw})
        write(f"{fetch}/tx-892.jsonl", rec("https://example.org/a.html", outcome="ok", sha256=sha, bytes=len(body)) + "\n"
              + rec("https://example.org/f.html", outcome="http_404", http=404) + "\n"
              + rec("https://example.org/g.html", outcome="error", error="timed out") + "\n")
        out1 = f"{self.tmp.name}/out1"
        r = self.build(out1, "--documents", f"{fetch}/tx-892.jsonl")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        # as after the move: the document on files (files root), the lines on main
        for x in json.load(open(f"{out1}/tx.documents.json"))["files"]:
            os.makedirs(os.path.dirname(f"{self.froot}/{x['path']}"), exist_ok=True)
            shutil.copy(f"{fetch}/blobs/{x['blob']}", f"{self.froot}/{x['path']}")
        first = open(f"{out1}/tx/{TX_CHECKED}/HB1/substance.jsonl", "rb").read()
        write(f"{bill}/substance.jsonl", first)
        kinds = [(l["source"], l["status"]) for l in map(json.loads, first.decode().splitlines()) if l["version"] is None]
        self.assertIn(("state_summary", "have"), kinds)
        self.assertIn(("fiscal_note", "tried_failed"), kinds)

        out2 = f"{self.tmp.name}/out2"  # extract's run: no fetch record, --carry-over
        r = self.build(out2, "--carry-over")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(open(f"{out2}/tx/{TX_CHECKED}/HB1/substance.jsonl", "rb").read(), first)
        self.assertEqual(json.load(open(f"{out2}/tx.stats.json"))["carried_over"], {"documents": 3})
        # the run that made the fetch lines made them all: none counts as carried (review nit)
        checks1 = json.load(open(f"{out1}/tx.checks.json"))
        self.assertEqual((checks1["made_by"], checks1["made_by_carried_lines"]), ([self.MADE_BY], []))

        # review finding 3b: the analysis listed twice is one held document, never also "link only"
        # 3c: the 404 fiscal note gone from metadata.json: its carried line is left out, and named
        md["documents"] = [md["documents"][0], md["documents"][2], md["documents"][3], dict(md["documents"][0], note="Analysis (Again)")]
        write(f"{bill}/metadata.json", json.dumps(md))
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-qam", "documents changed")
        out4 = f"{self.tmp.name}/out4"
        r = self.build(out4, "--carry-over")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        fourth = [json.loads(x) for x in open(f"{out4}/tx/{TX_CHECKED}/HB1/substance.jsonl")]
        a = [l for l in fourth if "https://example.org/a.html" in (l["link"], (l["original"] or {}).get("source_url"))]
        # held (its line, and the section inside it pointing at it), never "link only"
        self.assertEqual(sorted((l["source"], l["status"]) for l in a), [("sponsor_statement", "not_needed"), ("state_summary", "have")])
        old = {l["id"]: json.dumps(l, ensure_ascii=False) for l in map(json.loads, first.decode().splitlines())}
        held = next(l for l in a if l["status"] == "have")
        self.assertEqual(json.dumps(held, ensure_ascii=False), old[held["id"]])  # still byte for byte
        stats = json.load(open(f"{out4}/tx.stats.json"))
        self.assertEqual(stats["carried_over"], {"documents": 2, "listed_again": 1})
        gone = [i for i in old if "f.html" in i]
        self.assertEqual(stats["carried_over_dropped"], [f"tx~{TX_CHECKED}~HB1 {gone[0]}"])
        flags = json.load(open(f"{out4}/tx.checks.json"))["flags"]
        self.assertTrue([f for f in flags if "1 carried document lines left out" in f], flags)

        out3 = f"{self.tmp.name}/out3"  # without it, the fetch's lines would be lost
        r = self.build(out3)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        third = [json.loads(x) for x in open(f"{out3}/tx/{TX_CHECKED}/HB1/substance.jsonl")]
        self.assertNotIn(("state_summary", "have"), [(l["source"], l["status"]) for l in third if l["version"] is None])

    def test_the_earlier_scrape_is_carried_over_without_raw(self):
        il = f"{self.tmp.name}/il"
        make_bill(il, "il", "104th", "HB1")
        commit_all(il)
        run = lambda out, *more: subprocess.run([sys.executable, "-I", f"{HERE}/build.py", "il", "--repo", il, "--out",
                                                 out, "--made-by", self.MADE_BY, *more], capture_output=True, text=True)
        r = run(f"{self.tmp.name}/il-out0")
        self.assertIn("give --raw, or --carry-over", r.stderr)
        r = run(f"{self.tmp.name}/il-out1", "--carry-over")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        bill = f"{il}/country:us/state:il/sessions/104th/bills/HB1"
        with open(f"{self.tmp.name}/il-out1/il/104th/HB1/substance.jsonl") as f:
            ls = [json.loads(x) for x in f]
        # a line an earlier run made from the raw scrape (its made_by is that run's)
        earlier = dict(ls[0], id="state_summary:earlier:0", source="state_summary", status="have", how="earlier_scrape",
                       text="A synopsis from the scrape of 2026-07-01.", made_by="govbot substance builder fedcba987654")
        raw = json.dumps(earlier, ensure_ascii=False)
        write(f"{bill}/substance.jsonl", "".join(json.dumps(l, ensure_ascii=False) + "\n" for l in ls) + raw + "\n")
        r = run(f"{self.tmp.name}/il-out2", "--carry-over")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{self.tmp.name}/il-out2/il/104th/HB1/substance.jsonl") as f:
            self.assertIn(raw + "\n", f.read())
        # review finding 3a: once the bill's own data has a synopsis, the earlier one is left out (and named)
        md = json.load(open(f"{bill}/metadata.json"))
        md["abstracts"] = [{"note": "Synopsis As Introduced", "abstract": "A new synopsis."}]
        write(f"{bill}/metadata.json", json.dumps(md))
        r = run(f"{self.tmp.name}/il-out3", "--carry-over")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{self.tmp.name}/il-out3/il/104th/HB1/substance.jsonl") as f:
            ls = [json.loads(x) for x in f]
        self.assertEqual([(l["status"], l["text"]) for l in ls if l["source"] == "state_summary"], [("have", "A new synopsis.")])
        stats = json.load(open(f"{self.tmp.name}/il-out3/il.stats.json"))
        self.assertEqual(stats["carried_over_superseded"], ["il~104th~HB1 state_summary:earlier:0"])


WA_REPORT = "http://lawfilesext.leg.wa.gov/Biennium/2025-26/Htm/Bill%20Reports/House/"
html_link = lambda url: {"url": url, "media_type": "text/html"}


class EachLink(RepoCase):
    """each_link on a document rule (Substance's review of #721, 1): WA's "Report" lists the analysis before the
    hearing and each committee's report under one note, DE's "Fiscal Note" sometimes two notes. Without it a document
    is one line, for its first link."""
    RULES = [{"match": "^Report$", "source": "state_summary", "label_note": "a bill report"},
             {"match": "^Fiscal Note$", "source": "fiscal_note"}]

    def states(self, each_link):
        rules = [dict(r, each_link=True) if each_link else r for r in self.RULES]
        return {"wa": {"checked_on": "2025-2026", "document_sources": rules}}

    def build_with(self, states, *more, out=None):
        code = ("import runpy, sys; sys.path.insert(0, %r); import sessions; S = %r; "
                "sessions.settings = lambda st: sessions.settings_from(S, st); "
                "sys.argv = [%r, 'wa', '--repo', %r, '--out', %r] + %r; runpy.run_path(sys.argv[0], run_name='__main__')"
                % (HERE, states, f"{HERE}/build.py", self.repo, out or self.out, list(more)))
        return subprocess.run([sys.executable, "-c", code], capture_output=True, text=True)

    def bill(self, name, documents):
        make_bill(self.repo, "wa", "2025-2026", name)
        p = f"{self.repo}/country:us/state:wa/sessions/2025-2026/bills/{name}/metadata.json"
        md = json.load(open(p))
        md["documents"] = documents
        write(p, json.dumps(md))

    def docs(self, ls):
        return [l for l in ls if l["source"] in ("state_summary", "fiscal_note") and l["id"] != f"{l['source']}:status"]

    def test_one_line_per_link_and_single_links_unchanged(self):
        reports = [html_link(WA_REPORT + f) for f in ("1195%20HBA%20HOUS%2025.htm", "1195%20HBR%20APP%2025.htm",
                                                      "1195%20HBR%20HOUS%2025.htm")]
        de = [pdf(f"https://legis.delaware.gov/json/BillDetail/GetPdfDocument?fileAttachmentId={n}") for n in (656574, 656575)]
        self.bill("HB1195", [{"note": "Report", "date": "", "links": reports}, {"note": "Fiscal Note", "date": "", "links": de}])
        self.bill("HB1001", [{"note": "Report", "date": "", "links": [html_link(WA_REPORT + "1001%20HBA%20HOUS%2025.htm")]},
                             {"note": "Fiscal Note", "date": "", "links": de[:1]}])
        commit_all(self.repo)
        before, after = f"{self.tmp.name}/before", f"{self.tmp.name}/after"
        for out, on in ((before, False), (after, True)):
            r = self.build_with(self.states(on), out=out)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertTrue(json.load(open(f"{out}/wa.checks.json"))["ok"])
        old, new = self.docs(self.lines("wa", "2025-2026", "HB1195", out=before)), self.docs(self.lines("wa", "2025-2026", "HB1195", out=after))
        # today: one line per document, for its first link; the other links get no line
        self.assertEqual([(l["id"], l["label"]) for l in old],
                         [(f"state_summary:url:{reports[0]['url']}", "Report"), (f"fiscal_note:url:{de[0]['url']}", "Fiscal Note")])
        # each_link: a line per link, each with its own id and link, labelled by its file name (DE's names are all
        # "GetPdfDocument": by their query instead)
        self.assertEqual([(l["id"], l["link"], l["label"], l["status"]) for l in new],
                         [(f"state_summary:url:{x['url']}", x["url"], f"Report ({n})", "link_only") for x, n in
                          zip(reports, ("1195 HBA HOUS 25.htm", "1195 HBR APP 25.htm", "1195 HBR HOUS 25.htm"))]
                         + [(f"fiscal_note:url:{x['url']}", x["url"], f"Fiscal Note (fileAttachmentId={n})", "link_only")
                            for x, n in zip(de, (656574, 656575))])
        self.assertTrue(all(l["state_note"] == "a bill report" for l in new[:3]))
        self.assertEqual(new[0]["where_to_get_it"], old[0]["where_to_get_it"])
        # a document with one link: byte for byte the same with each_link or without
        with open(f"{before}/wa/2025-2026/HB1001/substance.jsonl", "rb") as f, \
             open(f"{after}/wa/2025-2026/HB1001/substance.jsonl", "rb") as g:
            self.assertEqual(f.read(), g.read())

    def test_labels_stay_with_their_files_and_a_link_listed_twice_is_one(self):
        """Review of #726, nits 1 and 2: reversing the links moves no label; the same URL twice is one file, whose line
        says it was listed again, and the other files keep their names."""
        a, b = (html_link(WA_REPORT + f) for f in ("5%20HBA%20HOUS%2025.htm", "5%20HBR%20APP%2025.htm"))
        de = [pdf(f"https://legis.delaware.gov/json/BillDetail/GetPdfDocument?fileAttachmentId={n}") for n in (1, 2)]
        self.bill("HB5", [{"note": "Report", "date": "", "links": [a, a, b]},
                          {"note": "Fiscal Note", "date": "", "links": de[::-1]}])
        commit_all(self.repo)
        r = self.build_with(self.states(True))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        new = self.docs(self.lines("wa", "2025-2026", "HB5"))
        self.assertEqual([(l["link"], l["label"]) for l in new],
                         [(a["url"], "Report (5 HBA HOUS 25.htm)"), (b["url"], "Report (5 HBR APP 25.htm)"),
                          (de[1]["url"], "Fiscal Note (fileAttachmentId=2)"), (de[0]["url"], "Fiscal Note (fileAttachmentId=1)")])
        self.assertEqual([l["state_note"] for l in new[:2]], ["a bill report; listed again", "a bill report"])

    def test_a_carried_line_from_before_each_link_becomes_its_links_own(self):
        """Review of #726, should-fix 1: fetched lines made with each_link off, rebuilt with it on and --carry-over
        (extract's rebuild, no fetch record): link 1's carried line takes its new label and drops the other links
        from other_formats, since they have lines of their own now. A second such run changes nothing."""
        links = [html_link(WA_REPORT + f) for f in ("7%20HBA%20HOUS%2025.htm", "7%20HBR%20APP%2025.htm")]
        self.bill("HB7", [{"note": "Report", "date": "", "links": links}])
        commit_all(self.repo)
        fetch = f"{self.tmp.name}/fetched"
        os.makedirs(f"{fetch}/blobs")
        body = b"<html><body><p>The analysis before the hearing, in its own words.</p></body></html>"
        sha = hashlib.sha256(body).hexdigest()
        write(f"{fetch}/blobs/{sha}", body)
        write(f"{fetch}/wa.jsonl", json.dumps({"bill_dir": "country:us/state:wa/sessions/2025-2026/bills/HB7",
                                               "url": links[0]["url"], "at": "2026-12-08T04:00:00Z", "http": None,
                                               "content_type": "text/html", "outcome": "ok", "sha256": sha,
                                               "bytes": len(body)}) + "\n")
        out1 = f"{self.tmp.name}/out1"
        r = self.build_with(self.states(False), "--documents", f"{fetch}/wa.jsonl", out=out1)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        bill = f"{self.repo}/country:us/state:wa/sessions/2025-2026/bills/HB7"
        for x in json.load(open(f"{out1}/wa.documents.json"))["files"]:  # as after the commit: the document held
            os.makedirs(os.path.dirname(f"{self.repo}/{x['path']}"), exist_ok=True)
            shutil.copy(f"{fetch}/blobs/{x['blob']}", f"{self.repo}/{x['path']}")
        shutil.copy(f"{out1}/wa/2025-2026/HB7/substance.jsonl", f"{bill}/substance.jsonl")
        old = self.docs(self.lines("wa", "2025-2026", "HB7", out=out1))
        self.assertEqual([(l["label"], len(l["original"]["other_formats"])) for l in old], [("Report", 1)])
        git(self.repo, "add", "-A")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-qm", "lines")
        out2, out3 = f"{self.tmp.name}/out2", f"{self.tmp.name}/out3"
        r = self.build_with(self.states(True), "--carry-over", out=out2)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(json.load(open(f"{out2}/wa.checks.json"))["ok"])
        new = self.docs(self.lines("wa", "2025-2026", "HB7", out=out2))
        self.assertEqual([(l["id"], l["status"], l["label"], (l["original"] or {}).get("other_formats")) for l in new],
                         [(old[0]["id"], "have", "Report (7 HBA HOUS 25.htm)", []),
                          (f"state_summary:url:{links[1]['url']}", "link_only", "Report (7 HBR APP 25.htm)", None)])
        self.assertEqual({k: v for k, v in new[0].items() if k not in ("label", "original", "made_by")},
                         {k: v for k, v in old[0].items() if k not in ("label", "original", "made_by")})
        shutil.copy(f"{out2}/wa/2025-2026/HB7/substance.jsonl", f"{bill}/substance.jsonl")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-qam", "split")
        r = self.build_with(self.states(True), "--carry-over", out=out3)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{out2}/wa/2025-2026/HB7/substance.jsonl", "rb") as f, open(f"{out3}/wa/2025-2026/HB7/substance.jsonl", "rb") as g:
            self.assertEqual(f.read(), g.read())

    def fetched(self, bill, bodies):
        """The archive fetch's record: {url: body} fetched ok for the bill. Returns the record's path."""
        fetch = f"{self.tmp.name}/fetched"
        os.makedirs(f"{fetch}/blobs", exist_ok=True)
        recs = []
        for url, body in bodies.items():
            sha = hashlib.sha256(body).hexdigest()
            write(f"{fetch}/blobs/{sha}", body)
            recs.append(json.dumps({"bill_dir": f"country:us/state:wa/sessions/2025-2026/bills/{bill}", "url": url,
                                    "at": "2026-12-08T04:00:00Z", "http": None, "content_type": "text/html",
                                    "outcome": "ok", "sha256": sha, "bytes": len(body)}))
        write(f"{fetch}/wa.jsonl", "\n".join(recs) + "\n")
        return f"{fetch}/wa.jsonl"

    def keep(self, bill, out):
        """As after the commit: the run's documents held in the repo, its lines the bill's current file."""
        d = f"{self.repo}/country:us/state:wa/sessions/2025-2026/bills/{bill}"
        with open(f"{out}/wa.documents.json") as f:
            files = json.load(f)["files"]
        for x in files:
            os.makedirs(os.path.dirname(f"{self.repo}/{x['path']}"), exist_ok=True)
            shutil.copy(f"{self.tmp.name}/fetched/blobs/{x['blob']}", f"{self.repo}/{x['path']}")
        shutil.copy(f"{out}/wa/2025-2026/{bill}/substance.jsonl", f"{d}/substance.jsonl")
        git(self.repo, "add", "-A")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-qm", "lines")

    def test_a_carried_file_listed_under_another_note_keeps_its_label(self):
        """Sartaj's review of #726, nit 1: one file listed under "Report" and "Fiscal Note". A --carry-over run with
        each_link splits only the Report rule's line; the fiscal note's line keeps its own label."""
        a, b = (html_link(WA_REPORT + f) for f in ("9%20HBA.htm", "9%20HBR.htm"))
        self.bill("HB9", [{"note": "Report", "date": "", "links": [a, b]}, {"note": "Fiscal Note", "date": "", "links": [b]}])
        commit_all(self.repo)
        rec = self.fetched("HB9", {b["url"]: b"<html><body><p>The committee's report, with its fiscal note.</p></body></html>"})
        out1, out2 = f"{self.tmp.name}/out1", f"{self.tmp.name}/out2"
        r = self.build_with(self.states(False), "--documents", rec, out=out1)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.keep("HB9", out1)
        r = self.build_with(self.states(True), "--carry-over", out=out2)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = {(l["source"], l["status"], l["label"]) for l in self.docs(self.lines("wa", "2025-2026", "HB9", out=out2))}
        self.assertEqual(got, {("state_summary", "link_only", "Report (9 HBA.htm)"), ("state_summary", "have", "Report (9 HBR.htm)"),
                               ("fiscal_note", "have", "Fiscal Note")})

    def test_two_links_to_the_same_bytes_stay_one_line_on_carry_over(self):
        """Sartaj's review of #726, nit 2: the fetch merged two links with the same bytes into one line ("listed
        again ..., at <link>"); the next --carry-over run gives the second link no false link_only line."""
        a, b = (html_link(WA_REPORT + f) for f in ("8%20HBA.htm", "8%20HBR.htm"))
        self.bill("HB8", [{"note": "Report", "date": "", "links": [a, b]}])
        commit_all(self.repo)
        body = b"<html><body><p>One report, posted at two addresses.</p></body></html>"
        rec = self.fetched("HB8", {a["url"]: body, b["url"]: body})
        out1, out2 = f"{self.tmp.name}/out1", f"{self.tmp.name}/out2"
        r = self.build_with(self.states(True), "--documents", rec, out=out1)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        first = self.docs(self.lines("wa", "2025-2026", "HB8", out=out1))
        self.assertEqual([(l["status"], l["state_note"]) for l in first],
                         [("have", f"a bill report; listed again as 'Report (8 HBR.htm)', at {b['url']}")])
        self.keep("HB8", out1)
        r = self.build_with(self.states(True), "--carry-over", out=out2)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        with open(f"{out1}/wa/2025-2026/HB8/substance.jsonl", "rb") as f, open(f"{out2}/wa/2025-2026/HB8/substance.jsonl", "rb") as g:
            self.assertEqual(f.read(), g.read())

    def test_a_held_link_points_at_its_own_original(self):
        """With the archive fetch's record: each fetched link is its own original with its own text and no other
        formats; a link the fetch didn't get stays link only. Without each_link the first fetched link is the line
        and the others its other_formats."""
        links = [html_link(WA_REPORT + f) for f in ("9%20HBA%20HOUS%2025.htm", "9%20HBR%20APP%2025.htm", "9%20HBR%20HOUS%2025.htm")]
        self.bill("HB9", [{"note": "Report", "date": "", "links": links}])
        commit_all(self.repo)
        fetch = f"{self.tmp.name}/fetched"
        os.makedirs(f"{fetch}/blobs")
        recs, shas = [], []
        for lk, words in zip(links[:2], ("The analysis before the hearing, in its own words.", "The Appropriations committee's report.")):
            body = f"<html><body><p>{words}</p></body></html>".encode()
            sha = hashlib.sha256(body).hexdigest()
            shas.append(sha)
            write(f"{fetch}/blobs/{sha}", body)
            recs.append(json.dumps({"bill_dir": "country:us/state:wa/sessions/2025-2026/bills/HB9", "url": lk["url"],
                                    "at": "2026-12-08T04:00:00Z", "http": None, "content_type": "text/html",
                                    "outcome": "ok", "sha256": sha, "bytes": len(body)}))
        write(f"{fetch}/wa.jsonl", "\n".join(recs) + "\n")
        before, after = f"{self.tmp.name}/before", f"{self.tmp.name}/after"
        for out, on in ((before, False), (after, True)):
            r = self.build_with(self.states(on), "--documents", f"{fetch}/wa.jsonl", out=out)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertTrue(json.load(open(f"{out}/wa.checks.json"))["ok"])
        old = self.docs(self.lines("wa", "2025-2026", "HB9", out=before))
        self.assertEqual([(l["status"], l["original"]["other_formats"]) for l in old],
                         [("have", [{"media_type": "text/html", "url": x["url"]} for x in links[1:]])])
        new = self.docs(self.lines("wa", "2025-2026", "HB9", out=after))
        self.assertEqual([(l["id"], l["status"]) for l in new],
                         [(f"state_summary:sha256:{shas[0]}", "have"), (f"state_summary:sha256:{shas[1]}", "have"),
                          (f"state_summary:url:{links[2]['url']}", "link_only")])
        held = new[:2]
        self.assertEqual([l["original"]["source_url"] for l in held], [x["url"] for x in links[:2]])
        self.assertEqual([l["original"]["other_formats"] for l in held], [[], []])
        self.assertEqual(len({l["original"]["path"] for l in held}), 2)
        self.assertIn("analysis before the hearing", held[0]["text"])
        self.assertIn("Appropriations committee", held[1]["text"])
        files = json.load(open(f"{after}/wa.documents.json"))["files"]
        self.assertEqual(sorted((x["path"], x["blob"]) for x in files), sorted((l["original"]["path"], l["original"]["sha256"]) for l in held))

    def test_each_link_is_checked(self):
        rule = {"match": "^Report$", "source": "state_summary"}
        sessions.settings_from({"wa": {"document_sources": [dict(rule, each_link=True)]}}, "wa")  # fine
        sessions.settings_from({"wa": {"document_sources": [dict(rule, each_link=False)]}}, "wa")
        bad = [({"document_sources": [dict(rule, each_link="yes")]}, "each_link is true or false"),
               ({"document_sources": [dict(rule, each_link=1)]}, "each_link is true or false"),
               ({"document_sources": [dict(rule, skip=True, each_link=True)]}, "on a rule that skips"),
               ({"each_link": True, "document_sources": [rule]}, "not at each_link"),
               ({"version_sources": [{"match": ".", "source": "state_text", "each_link": True}]}, "not at version_sources/0/each_link"),
               ({"also_inside": [{"document_match": ".", "source": "sponsor_statement", "label": "x", "each_link": True}]},
                "not at also_inside/0/each_link")]
        for entry, says in bad:
            with self.assertRaisesRegex(ValueError, "states.json wa: .*" + re.escape(says), msg=entry):
                sessions.settings_from({"wa": entry}, "wa")
        states = json.load(open(f"{HERE}/states.json"))
        for st in states:  # the real file: every entry reads
            if not st.startswith("_"):
                sessions.settings_from(states, st)
        self.bill("HB1", [])
        commit_all(self.repo)
        r = self.build_with({"wa": bad[0][0]})
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(r.stderr.strip(), "states.json wa: document_sources rule 1: each_link is true or false, not 'yes'")


class BuiltRepoSettings(RepoCase):
    """states.json's settings for sc, ms, mt, me, ut, nv and ok (2027-01-01): each label found in their data (or
    their last finished session) goes to the source it really is, and a dropped field says so."""

    def one_bill(self, st, sess, versions=(), documents=(), **fields):
        make_bill(self.repo, st, sess, "B1", with_text=False)
        d = f"{self.repo}/country:us/state:{st}/sessions/{sess}/bills/B1"
        md = json.load(open(f"{d}/metadata.json"))
        link = lambda i: [{"url": f"https://example.org/{st}/{i}.pdf", "media_type": "application/pdf"}]
        md["versions"] = [{"note": n, "date": "", "links": link(f"v{i}")} for i, n in enumerate(versions)]
        md["documents"] = [{"note": n, "date": "", "links": link(f"d{i}")} for i, n in enumerate(documents)]
        md.update(fields)
        write(f"{d}/metadata.json", json.dumps(md))
        return d

    def saved_version(self, d, url, note, media_type, fname, original, words):
        """A bill's only version, with its original and extracted text held (as the extract step saves them)."""
        md = json.load(open(f"{d}/metadata.json"))
        md["versions"] = [{"note": note, "date": "", "links": [{"url": url, "media_type": media_type}]}]
        write(f"{d}/metadata.json", json.dumps(md))
        write(f"{d}/files/{fname}", original)
        stem, tool = fname.rsplit(".", 1)[0], "BeautifulSoup html.parser"
        write(f"{d}/files/{stem}_extracted.txt", f"Extracted With: {tool}\n\n" + "=" * 80 + "\n\n" + words)

    def sorted_lines(self, st, sess):
        r = self.build(st)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue(json.load(open(f"{self.out}/{st}.checks.json"))["ok"])
        return self.lines(st, sess, "B1")

    def assert_sorted(self, st, sess, versions=(), documents=(), **fields):
        """versions/documents: (label, the source it must go to, or None when left out)."""
        self.one_bill(st, sess, [n for n, _ in versions], [n for n, _ in documents], **fields)
        commit_all(self.repo)
        ls = self.sorted_lines(st, sess)
        by_label = {}
        for l in ls:
            if l["label"]:
                by_label.setdefault(l["label"], []).append(l["source"])
        for label, want in list(versions) + list(documents):
            self.assertEqual(by_label.get(label), [want] if want else None, f"{st}: {label!r}")
        return ls

    def test_sc_long_title_is_a_title_not_a_summary_and_page_words_are_named(self):
        self.assertEqual(json.load(open(f"{HERE}/states.json"))["sc"]["checked_on"], "2027-2028")
        d = self.one_bill("sc", "2027-2028", title="Homestead Exemption", subject=["Taxation"],
                          abstracts=[{"note": "description", "abstract": "A BILL TO AMEND THE SOUTH CAROLINA CODE OF LAWS ..."}])
        # every SC page has the legend (and many the strike style), so the builder's check fires (the note says so)
        self.saved_version(d, "https://www.scstatehouse.gov/sess127_2027-2028/prever/3257_20261210.htm", "12/10/2026", "text/html",
                           "3257_20261210_12102026.htm", "<style>span.scstrike {text-decoration:line-through;}</style>"
                           "<p><s>Indicates Matter Stricken</s></p><p>A bill TO AMEND ...</p>",
                           "South Carolina General Assembly127th Session, 2027-2028 STATUS INFORMATION ... " + "A bill TO AMEND words. " * 20)
        commit_all(self.repo)
        ls = self.sorted_lines("sc", "2027-2028")
        titles = [(l["label"], l["text"]) for l in ls if l["source"] == "state_title"]
        self.assertEqual(titles, [("subject label", "Homestead Exemption"),
                                  ("long title", "A BILL TO AMEND THE SOUTH CAROLINA CODE OF LAWS ...")])
        long = next(l for l in ls if l["label"] == "long title")
        self.assertIn("state_mislabels", {c["code"] for c in long["caveats"]})
        self.assertEqual([l["status"] for l in ls if l["source"] == "state_summary"], ["not_published"])
        text = next(l for l in ls if l["source"] == "state_text")
        self.assertEqual(text["status"], "have")
        self.assertEqual({c["code"] for c in text["caveats"]} & {"page_text_mixed_in", "deleted_words_unmarked"},
                         {"page_text_mixed_in", "deleted_words_unmarked"})
        self.assertIn("class 'scstrike'", text["state_note"])
        self.assertIn("'scstrikered'", text["state_note"])
        # a subject is read, if OpenStates ever fills it
        self.assertEqual([(l["status"], l["items"]) for l in ls if l["source"] == "state_tags"], [("have", ["Taxation"])])
        # amended printed versions are bill text, and reports are journal entries: neither is "none for this bill"
        for src in ("amendment_text", "committee_report"):
            st = next(l for l in ls if l["source"] == src)
            self.assertEqual((st["status"], st["where_to_get_it"].split(" (")[0]), ("not_collected", "House/Senate Journal HTML"), src)

    def test_ms_committee_names_are_not_subjects_and_amendments_are_not_bill_text(self):
        ls = self.assert_sorted("ms", "20262E", versions=[
            ("As Introduced", "pdf_text"), ("Committee Substitute", "pdf_text"), ("Current version", "pdf_text"),
            ("Amendment No 1 (Adopted) (Voice Vote)", "amendment_text"),
            ("Committee Amendment No 1 (Adopted) (Voice Vote)", "amendment_text"),
            ("Substitute No 1 for Committee Amendment No 1 (Adopted) (Voice Vote)", "amendment_text"),
            ("Amendment Report for Senate Bill No. 2272", "amendment_text")],
            documents=[("Veto", None)], subject=["Judiciary B", "Judiciary, Division A"])
        tags = [l for l in ls if l["source"] == "state_tags"]
        self.assertEqual([(l["status"], l["items"]) for l in tags], [("not_published", None)])
        self.assertIn("committee names", tags[0]["state_note"])
        self.assertEqual(next(l for l in ls if l["source"] == "state_title")["label"], "short title")

    def test_mt_amendments_notes_and_veto_letters(self):
        self.assert_sorted("mt", "2027", versions=[
            ("LC0532.pdf", "pdf_text"), ("HB0136_1.pdf", "pdf_text"), ("HB0794_X(1).pdf", "pdf_text"),
            ("HB0002_X-pre_veto.pdf", "pdf_text"), ("HB0259_2.2.pdf", "pdf_text"),
            ("HB0304.001.001_Amendments-in-Context_final-full.pdf", "amendment_text"),
            ("SB0113.001.001_Amendments-in Context_final-not condensed(1).pdf", "amendment_text"),
            ("HB0013.001.008_combo_final-condensed.pdf", "amendment_text"),
            ("HB0638.001.004.pdf", "amendment_text"), ("HB0002.AP.003.pdf", "amendment_text"),
            ("HB0555 Legal Review Note.pdf", None), ("HB0368GovVeto.pdf", None), ("SB-188-Veto-Poll.pdf", None),
            ("25.05.05 - Ltr. to Speaker Ler, President Regier - HB 283.pdf", None)],
            documents=[("Fiscal Note: HB0552_1.pdf", "fiscal_note")])

    def test_me_amendments_and_fiscal_notes(self):
        self.assert_sorted("me", "133", versions=[
            ("LD 17 HP 10", "pdf_text"), ("Chapter 631", "pdf_text"),
            ("Amendment C-A (H-843)", "amendment_text"), ("Amendment S-A to C-A (S-482)", "amendment_text")],
            documents=[("LD 1 SP 8 - Fiscal Note", "fiscal_note"), ("Amendment C-A (H-843) - Fiscal Note", "fiscal_note"),
                       ("Fiscal Status - Fiscal Note", "fiscal_note")])

    def test_me_bill_without_a_fiscal_note_or_report_document(self):
        # fiscal notes are collected (as links), so a bill without one has none; reports are only action text
        self.one_bill("me", "133", versions=["LD 17 HP 10"])
        commit_all(self.repo)
        ls = self.sorted_lines("me", "133")
        status = {l["source"]: l["status"] for l in ls if l["id"].endswith(":status")}
        self.assertEqual((status["fiscal_note"], status["committee_report"]), ("none_for_this_bill", "not_collected"))

    def test_nv_long_title_amendments_and_work_sessions(self):
        ls = self.assert_sorted("nv", "84", versions=[
            ("As Introduced", "pdf_text"), ("Reprint 1", "pdf_text"), ("As Enrolled", "pdf_text"),
            ("Amendment 13", "amendment_text")],
            documents=[("Fiscal Note: Department of Tourism and Cultural Affairs  (As Introduced)", "fiscal_note"),
                       ("AB3 Work Session Document", "committee_report"),
                       ("AB 5 Work Session Document with Amendments", "amendment_summary"),
                       ("AB4 Support Letter - submitted by someone", None)],
            other_titles=[{"title": "AN ACT relating to legislative records; ...", "note": ""}])
        self.assertEqual([l["label"] for l in ls if l["source"] == "state_title"], ["one-line summary", "long title"])
        # the work session document with amendments is also the committee's record of the work session
        inside = [l for l in ls if l["source"] == "committee_report" and l["label"].startswith("the committee's work session")]
        self.assertEqual([(l["status"], l["state_note"]) for l in inside],
                         [("link_only", "inside the document 'AB 5 Work Session Document with Amendments'")])
        self.assertTrue(inside[0]["label"].endswith("its link needs a sign-in with a free Nevada Legislature account"), inside[0]["label"])
        notes = [l["state_note"] or "" for l in ls if l["label"] in ("AB3 Work Session Document", "AB 5 Work Session Document with Amendments")]
        self.assertTrue(len(notes) == 2 and all("free Nevada Legislature account" in n for n in notes), notes)

    def test_ok_amendments_but_not_substitutes(self):
        self.assert_sorted("ok", "2027", versions=[
            ("Introduced", "pdf_text"), ("Engrossed", "pdf_text"), ("Floor (House)", "pdf_text"),
            ("Amended And Engrossed", "pdf_text"), ("House Committee Substitute", "pdf_text"),
            ("Policy Committee Recommendation", "pdf_text"),
            ("SB1237 (3-04-26) (BULLARD) FS FA1.PDF", "pdf_text"),  # a floor substitute: the bill's whole text
            ("Committee Amendment 1", "amendment_text"), ("1 Floor Amendment by KANE", "amendment_text"),
            ("Proposed Policy Committee Substitute 1 - Amendment 1", "amendment_text"),
            ("SB2040 (3-17-26) (JETT) FA1.PDF", "amendment_text"), ("HB3467 (4-27-26) (PUGH) RT FA2.PDF", "amendment_text"),
            ("SB2071 (3-04-26) (MURDOCK) WDFA1.PDF", "amendment_text")],
            documents=[("House Committee Report", "committee_report"), ("Scheduled House CCR 1(A)", "committee_report"),
                       ("HB2728 HCR2.PDF", "committee_report")])

    def test_ut_comparisons_left_out_and_sections_read(self):
        ls = self.assert_sorted("ut", "2027", versions=[
            ("Introduced", "pdf_text"), ("Substitute #1", "pdf_text"), ("Amended 1/26/2026 10:01:198", "pdf_text"),
            ("Comparison to Original Bill", None), ("Comparison to Sub #1", None),
            ("House Amendment 1", "amendment_text"), ("Senate Amendment 2", "amendment_text"),
            ("Amended Excerpts 1/26/2026 10:01:198", "amendment_text"), ("Dynamic Fiscal Note", "fiscal_note")],
            documents=[("Fiscal Note", "fiscal_note"), ("House Committee Report", "committee_report"),
                       ("Senate Transmittal Letter 1", None)],
            citations=[{"citation": "53G-8-203", "citation_type": "proposed", "publication": "Utah Code"}])
        cites = [l for l in ls if l["source"] == "state_statutes"]
        self.assertEqual([(l["status"], l["items"]) for l in cites], [("have", ["53G-8-203"])])
        self.assertIn("leaves out the sections a bill enacts", cites[0]["state_note"])
        self.assertEqual(cites[0]["label"], "code sections it amends or repeals")
        # each version's XML exists, but extract saved its PDF: the state_text line says where the XML is, not "none"
        xml = [l for l in ls if l["source"] == "state_text"]
        self.assertEqual([(l["status"], l["where_to_get_it"].split(":")[0]) for l in xml], [("not_collected", "OpenStates versions (text/xml)")])

    def test_ut_xml_text_says_deleted_words_run_together(self):
        # Utah's XML marks deletions with ea="erase", which the builder's check doesn't see: the settings say it as a code
        d = self.one_bill("ut", "2027")
        self.saved_version(d, "https://le.utah.gov/Session/2027/bills/static/HB0136.xml", "Substitute #4", "text/xml",
                           "HB0136_Substitute_4.xml", '<bill><amend anum="0" ea="erase">fifty</amend>'
                           '<amend anum="0" ea="amend">sixty</amend> days</bill>', "The board shall act within fifty sixty days. " * 20)
        commit_all(self.repo)
        ls = self.sorted_lines("ut", "2027")
        text = next(l for l in ls if l["source"] == "state_text")
        self.assertEqual((text["status"], text["read_from"]), ("have", "xml"))
        self.assertEqual([c["code"] for c in text["caveats"]].count("deleted_words_unmarked"), 1)
        self.assertIn('ea="erase"', text["state_note"])
        self.assertNotIn("no caveat", text["state_note"])
        # no citations: OpenStates leaves out enacted sections, so that's not "none for this bill"
        cites = next(l for l in ls if l["source"] == "state_statutes")
        self.assertEqual((cites["status"], cites["where_to_get_it"].split(";")[0]), ("not_collected", "bill JSON sectionAffectedList[].secNo"))


if __name__ == "__main__":
    unittest.main()
