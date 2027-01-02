"""Offline tests for a new session repo's first night in extract (fl-2025, 2027-01-01): a repo with no bills yet is a
green no-op (scripts/no_bills.sh, called by action.yml's extract step), and save.sh doesn't fail on it either.

Run: cd actions/extract && python3 -m unittest test_first_night
"""

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
NO_BILLS = HERE / "scripts" / "no_bills.sh"
SAVE = HERE / "scripts" / "save.sh"
ACTION = HERE / "action.yml"
BILLS = "country:us/state:fl/sessions/2025/bills"
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "t",
       "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t"}


def git(cwd, *a):
    return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True, env=ENV).stdout.strip()


class NoBills(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.ws = Path(self.tmp.name) / "ws"
        (self.ws / ".windycivi").mkdir(parents=True)
        (self.ws / ".windycivi" / "layout").write_text("two_branch\n")
        self.out = Path(self.tmp.name) / "out"
        self.summary = Path(self.tmp.name) / "summary"

    def tearDown(self):
        self.tmp.cleanup()

    def run_it(self):
        self.out.write_text("")
        self.summary.write_text("")
        return subprocess.run(["bash", str(NO_BILLS)], cwd=self.ws, capture_output=True, text=True,
                              env={**ENV, "GITHUB_OUTPUT": str(self.out), "GITHUB_STEP_SUMMARY": str(self.summary)})

    def test_a_repo_as_created_is_a_no_op(self):
        r = self.run_it()
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("ℹ️ No bills in this repo yet (its first format hasn't run): nothing to extract.", r.stdout)
        outs = dict(line.split("=", 1) for line in self.out.read_text().splitlines())
        self.assertEqual(outs, {"extracted-now": "0", "total-bills": "0", "already-processed": "0",
                                "unavailable": "0", "errors": "0", "no-bills": "true"})
        self.assertIn("No bills in this repo yet", self.summary.read_text())

    def test_an_empty_country_folder_is_a_no_op_too(self):
        (self.ws / BILLS).mkdir(parents=True)
        self.assertEqual(self.run_it().returncode, 0)
        self.assertIn("no-bills=true", self.out.read_text())

    def test_a_repo_with_a_bill_runs_extraction(self):
        (self.ws / BILLS / "HB1").mkdir(parents=True)
        (self.ws / BILLS / "HB1" / "metadata.json").write_text("{}")
        r = self.run_it()
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertEqual(r.stdout, "")
        self.assertEqual(self.out.read_text(), "", "outputs are the extraction's own then")

    def marker(self, text):
        (self.ws / ".windycivi" / "last-processed-sha").write_text(text)

    def test_no_bills_though_format_has_run_is_red(self):
        # A wrong session id files every bill under .windycivi/errors/wrong_session/: format ran, the repo has no
        # bills. That was red before no_bills.sh, and stays red, with the reason (Sartaj's review of 16e68af, nit 2).
        self.marker("0123456789abcdef0123456789abcdef01234567\n")
        r = self.run_it()
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertIn("::error title=No bills::Format has run (0123456) but this repo has no bills: "
                      "check .windycivi/errors/", r.stdout)
        self.assertNotIn("first format hasn't run", r.stdout)
        self.assertIn("no-bills=true", self.out.read_text(), "the save step skips")
        self.assertIn("No bills, though format has run", self.summary.read_text())

    def test_an_empty_or_blank_marker_is_never_formatted(self):
        for text in ("", "\n", "  \n\n"):
            with self.subTest(marker=repr(text)):
                self.marker(text)
                self.assertEqual(self.run_it().returncode, 0)

    def test_never_formatted_is_the_same_rule_as_format_marker_sh(self):
        marker_sh = HERE.parent / "format" / "marker.sh"
        m = self.ws / ".windycivi" / "last-processed-sha"
        for text in (None, "", "\n", " \t\n", "abc123\n", "abc123"):
            with self.subTest(marker=repr(text)):
                if text is None:
                    m.unlink(missing_ok=True)
                else:
                    m.write_text(text)
                fmt = subprocess.run(["bash", "-c", f'source "{marker_sh}"; never_formatted "{m}"'],
                                     capture_output=True, text=True).returncode == 0
                ours = self.run_it().returncode == 0
                self.assertEqual(ours, fmt)

    def test_the_extract_step_calls_it_and_the_save_step_skips_on_it(self):
        text = ACTION.read_text()
        self.assertIn('no_bills=0; bash "${{ github.action_path }}/scripts/no_bills.sh" || no_bills=$?\n'
                      '        if [ "$no_bills" = 0 ]; then exit 0; fi\n'
                      '        if [ "$no_bills" = 2 ]; then exit 1; fi', text)
        self.assertIn("steps.extract.outputs.no-bills != 'true'", text)
        self.assertNotIn("Data directory not found", text)

    def test_the_step_snippet_under_actions_bash(self):
        # The three lines as GitHub runs them (bash -e -o pipefail): green, red, or on to extraction.
        snippet = ('no_bills=0; bash "$NB" || no_bills=$?\n'
                   'if [ "$no_bills" = 0 ]; then exit 0; fi\nif [ "$no_bills" = 2 ]; then exit 1; fi\necho EXTRACT\n')
        def step():
            return subprocess.run(["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", snippet], cwd=self.ws,
                                  capture_output=True, text=True, env={**ENV, "NB": str(NO_BILLS)})
        r = step()
        self.assertEqual((r.returncode, "EXTRACT" in r.stdout), (0, False), "never formatted: green")
        self.marker("abc123\n")
        r = step()
        self.assertEqual((r.returncode, "EXTRACT" in r.stdout), (1, False), "formatted, no bills: red")
        (self.ws / BILLS / "HB1").mkdir(parents=True)
        r = step()
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "EXTRACT"), "bills: extraction runs")


class SaveOnAnEmptyRepo(unittest.TestCase):
    def test_save_exits_0_and_commits_nothing(self):
        with tempfile.TemporaryDirectory() as t:
            t = Path(t)
            git(t, "init", "-q", "--bare", "-b", "main", "origin.git")
            git(t, "clone", "-q", str(t / "origin.git"), "seed")
            (t / "seed" / ".windycivi").mkdir()
            (t / "seed" / ".windycivi" / "layout").write_text("two_branch\n")
            (t / "seed" / "README.md").write_text("# Florida 2025\n")
            git(t / "seed", "add", "-A")
            git(t / "seed", "commit", "-qm", "Initial files from jurisdictions.yml")
            git(t / "seed", "push", "-q", "origin", "HEAD:main")
            before = git(t / "origin.git", "rev-parse", "main")
            git(t, "clone", "-q", "--depth", "1", f"file://{t / 'origin.git'}", "ws")
            r = subprocess.run(["bash", str(SAVE), "--state", "fl", "--view", str(t / "no-view")], cwd=t / "ws",
                               capture_output=True, text=True, env=ENV)
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assertNotIn("pathspec", r.stdout + r.stderr)
            self.assertEqual(git(t / "origin.git", "rev-parse", "main"), before, "nothing pushed")


if __name__ == "__main__":
    unittest.main()
