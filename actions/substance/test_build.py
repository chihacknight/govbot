#!/usr/bin/env python3
"""Offline tests for build.py on any repo: a state with no settings, a session other than the one its settings
were checked on, and a repo holding several sessions (sessions.py). Made-up repos, no network.

    cd actions/substance && python3 test_build.py      (needs jsonschema)
"""
import json, os, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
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


class AnyRepo(unittest.TestCase):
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

    def test_a_state_with_no_settings(self):
        self.assertNotIn("fl", json.load(open(f"{HERE}/states.json")))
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

    def test_a_session_other_than_the_one_checked(self):
        make_bill(self.repo, "tx", "891", "HB1")
        commit_all(self.repo)
        r = self.build("tx")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        for l in self.lines("tx", "891", "HB1"):
            self.assertIn("settings_checked_on_other_session", self.codes(l))
            says = next(c["says"] for c in l["not_checked"] if c["code"] == "settings_checked_on_other_session")
            self.assertIn(f"its {TX_CHECKED} session, not on this one (891)", says)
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


if __name__ == "__main__":
    unittest.main()
