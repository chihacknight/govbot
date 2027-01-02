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

    def test_the_extract_step_calls_it_and_the_save_step_skips_on_it(self):
        text = ACTION.read_text()
        self.assertIn('if bash "${{ github.action_path }}/scripts/no_bills.sh"; then\n          exit 0', text)
        self.assertIn("steps.extract.outputs.no-bills != 'true'", text)
        self.assertNotIn("Data directory not found", text)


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
