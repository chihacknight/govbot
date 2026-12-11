#!/usr/bin/env python3
"""
Offline tests for the redirect guard (moved.py).

Nothing here calls GitHub: every `gh api` answer is a fake. Run from this
directory:  python3 test_moved.py
"""

import importlib.util
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


moved = load("moved")


def gh(answers):
    """A fake `gh api repos/<x>`: {full_repo: (code, stdout, stderr)}; else 404."""
    calls = []

    def run(full_repo):
        calls.append(full_repo)
        return answers.get(full_repo, (1, "", "gh: Not Found (HTTP 404)"))

    run.calls = calls
    return run


def found(full_name):
    return (0, '{"full_name": "%s", "archived": false}' % full_name, "")


class RepoStatus(unittest.TestCase):
    def test_missing(self):
        self.assertEqual(moved.repo_status("o/r", gh({})), ("missing", ""))

    def test_exists_ignores_case(self):
        run = gh({"govbot-data/wy-legislation": found("govbot-data/WY-legislation")})
        self.assertEqual(moved.repo_status("govbot-data/wy-legislation", run)[0], "exists")

    def test_redirect(self):
        # `gh api` follows the redirect; the answer names the new place.
        run = gh({"govbot-data/wy-legislation": found("govbot-history/wy-legislation-data")})
        self.assertEqual(
            moved.repo_status("govbot-data/wy-legislation", run),
            ("redirects", "govbot-history/wy-legislation-data"),
        )

    def test_other_errors_are_unknown_not_missing(self):
        run = gh({"o/r": (1, "", "gh: Bad credentials (HTTP 401)")})
        self.assertEqual(moved.repo_status("o/r", run)[0], "unknown")
        run = gh({"o/r": (0, "not json", "")})
        self.assertEqual(moved.repo_status("o/r", run)[0], "unknown")


class RefuseToCreate(unittest.TestCase):
    NEW = "govbot-history/wy-legislation-data"

    def test_free_name_is_allowed(self):
        self.assertIsNone(moved.refuse_to_create("govbot-data/wy-legislation", gh_run=gh({})))

    def test_redirecting_name_is_refused(self):
        run = gh({"govbot-data/wy-legislation": found(self.NEW)})
        reason = moved.refuse_to_create("govbot-data/wy-legislation", gh_run=run)
        self.assertIn("redirects to " + self.NEW, reason)


    def test_fresh_repo_may_take_the_name_it_replaces(self):
        hist = "govbot-history/tx-90r-pre-fresh-2026-12-11"
        run = gh({"govbot-data/tx-90r": found(hist)})
        self.assertIsNone(moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=hist))

    def test_fresh_override_is_narrow(self):
        hist = "govbot-history/tx-90r-pre-fresh-2026-12-11"
        # redirects somewhere else (an archived session, a rename): refused
        run = gh({"govbot-data/tx-90r": found("govbot-archive/tx-90r")})
        self.assertIn("not to the fresh-repo history copy", moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=hist))
        # names that don't follow the rule: refused even when the redirect matches
        for bad in ("govbot-history/tx-90r", "govbot-history/tx-legislation-data", "govbot-archive/tx-90r-pre-fresh-2026-12-11",
                    "govbot-history/tx-90r-pre-fresh-latest", "govbot-history/tx-89r-pre-fresh-2026-12-11",
                    "govbot-history/tx-90r-pre-fresh-x-pre-fresh-2026-12-11",  # a doubled suffix
                    "govbot-history/tx-90r-pre-fresh-2026-13-45",  # not a date
                    "govbot-history/tx-90r-pre-fresh-2026-02-30",
                    "govbot-history/tx-90r-pre-fresh-2026-12-11-extra",
                    "govbot-history/tx-90rx-pre-fresh-2026-12-11"):
            run = gh({"govbot-data/tx-90r": found(bad)})
            self.assertIsNotNone(moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=bad), bad)
        # only for govbot-data
        run = gh({"govbot-archive/tx-90r": found("govbot-history/tx-90r-pre-fresh-2026-12-11")})
        self.assertIsNotNone(moved.refuse_to_create("govbot-archive/tx-90r", gh_run=run,
                                                    replacing="govbot-history/tx-90r-pre-fresh-2026-12-11"))
        # an existing repo or an unreadable answer is still refused
        run = gh({"govbot-data/tx-90r": found("govbot-data/tx-90r")})
        self.assertIn("already exists", moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=hist))
        run = gh({"govbot-data/tx-90r": (1, "", "connection reset")})
        self.assertIn("couldn't confirm", moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=hist))

    def test_fresh_override_ignores_case_like_github(self):
        hist = "govbot-history/TX-90R-Pre-Fresh-2026-12-11"
        run = gh({"govbot-data/tx-90r": found("govbot-history/tx-90r-pre-fresh-2026-12-11")})
        self.assertIsNone(moved.refuse_to_create("govbot-data/tx-90r", gh_run=run, replacing=hist))

    def test_fresh_history_name(self):
        self.assertEqual(moved.fresh_history_name("govbot-data/dc-legislation", "2026-12-11"),
                         "govbot-history/dc-legislation-pre-fresh-2026-12-11")
        for repo, date in (("govbot-archive/x", "2026-12-11"), ("govbot-data/x", "12-11"), ("govbot-data/x", ""),
                           ("govbot-data/x", "2026-13-45"), ("govbot-data/x", "2026-12-11-pre-fresh-2026-12-11")):
            with self.assertRaises(ValueError):
                moved.fresh_history_name(repo, date)

    def test_existing_or_unknown_is_refused(self):
        run = gh({"o/a": found("o/a"), "o/b": (1, "", "connection reset")})
        self.assertIn("already exists", moved.refuse_to_create("o/a", gh_run=run))
        self.assertIn("couldn't confirm", moved.refuse_to_create("o/b", gh_run=run))


if __name__ == "__main__":
    unittest.main(verbosity=2)
