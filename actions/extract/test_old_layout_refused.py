#!/usr/bin/env python3
"""Offline tests: action.yml refuses a data repo with no .windycivi/layout marker (the retired old layout).

The "Repo layout" step's own bash is run from action.yml, as the runner runs it, in a checkout of a local
server (test_files_branch.Server). Nothing is extracted or committed, and the save step can't run.

    cd actions/extract && python3 -m unittest test_old_layout_refused
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from test_files_branch import Server, git  # noqa: E402

REFUSAL = ("::error::No .windycivi/layout marker: this repo isn't in the two-branch layout. Extract's old layout "
           "is retired (it could commit conflict markers and drop extract's stamps). Make the repo fresh with the "
           "fresh-repo tool, or write the marker if it already is two-branch.")


def steps():
    return yaml.safe_load((HERE / "action.yml").read_text())["runs"]["steps"]


class OldLayoutRefused(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def run_layout_step(self, ws):
        """The "Repo layout" step's run: script, with the runner's shell (bash -eo pipefail) and its env."""
        step = next(s for s in steps() if s.get("id") == "layout")
        self.assertNotIn("${{", step["run"], "the step reads its inputs from env, so it can run here as is")
        script = self.root / "layout-step.sh"
        script.write_text(step["run"])
        out = self.root / "github-output"
        out.write_text("")
        # A pipenv that does nothing: the two-branch path installs the substance builder's checks with it
        bin_dir = self.root / "bin"
        bin_dir.mkdir(exist_ok=True)
        (bin_dir / "pipenv").write_text("#!/bin/sh\nexit 0\n")
        (bin_dir / "pipenv").chmod(0o755)
        env = {**os.environ, "ACTION_PATH": str(HERE.resolve()), "GITHUB_OUTPUT": str(out),
               "RUN_URL": "https://example.org/run/1", "PATH": f"{bin_dir}{os.pathsep}{os.environ['PATH']}"}
        r = subprocess.run(["bash", "--noprofile", "--norc", "-eo", "pipefail", str(script)], cwd=ws,
                           capture_output=True, text=True, env=env)
        return r, out.read_text()

    def server_refs(self, server):
        return git(server.bare, "for-each-ref", "--format=%(refname) %(objectname)")

    def test_a_repo_with_no_marker_is_refused_and_nothing_is_committed(self):
        server = Server(self.root, with_files=False, originals_on_main=True, marker=None)
        ws = server.checkout()
        head, refs = git(ws, "rev-parse", "HEAD"), self.server_refs(server)
        r, output = self.run_layout_step(ws)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("📐 Layout: old_layout", r.stdout)
        self.assertIn(REFUSAL, r.stdout.splitlines())
        self.assertNotIn("layout=", output, "no layout output: the save step, which needs two_branch, can't run")
        self.assertEqual(git(ws, "rev-parse", "HEAD"), head, "nothing committed")
        self.assertEqual(git(ws, "status", "--porcelain"), "", "nothing written")
        self.assertEqual(self.server_refs(server), refs, "nothing pushed")

    def test_a_two_branch_repo_still_passes(self):
        server = Server(self.root, with_files=False)
        r, output = self.run_layout_step(server.checkout())
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("layout=two_branch", output.splitlines())
        self.assertNotIn("::error::", r.stdout)

    def test_no_step_after_the_layout_step_runs_without_two_branch(self):
        # A step with no `if:` runs only when every step before it worked (the layout step failed: skipped). A
        # step with its own `if:` must ask for two_branch itself: always() would run it after the refusal.
        names = [s["name"] for s in steps()]
        after = steps()[[s.get("id") for s in steps()].index("layout") + 1:]
        self.assertTrue(after)
        for step in after:
            cond = step.get("if")
            if cond is not None:
                self.assertIn("steps.layout.outputs.layout == 'two_branch'", cond, step["name"])
            self.assertNotIn("old_layout", str(cond), step["name"])
        self.assertNotIn("Commit Changes", names, "the old layout's own commit step is gone")
        self.assertNotIn("text_extraction_running", (HERE / "action.yml").read_text(), "the auto-commit loop is gone")


if __name__ == "__main__":
    unittest.main()
