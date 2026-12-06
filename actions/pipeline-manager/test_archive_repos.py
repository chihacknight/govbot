#!/usr/bin/env python3
"""
Offline tests for archive_repos.py: the govbot-archive org's finished sessions.

Nothing here calls GitHub: every `gh api` answer is a fake. Run from this
directory:  python3 test_archive_repos.py
"""

import importlib.util
import json
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


tool = load("archive_repos")
STATES = {"tx", "wy", "nh", "ca"}


def dirs(*names):
    return (0, json.dumps([{"name": n, "type": "dir"} for n in names] + [{"name": "README.md", "type": "file"}]), "")


def gh(answers):
    """A fake `gh api <path>`: {path: (code, stdout, stderr)}; anything else is a 404."""

    def run(path):
        return answers.get(path, (1, "", f"gh: Not Found (HTTP 404) {path}"))

    return run


def org(*names):
    return {f"orgs/{tool.ORG}/repos?per_page=100&page=1": (0, json.dumps([{"name": n} for n in names]), "")}


def session_repo(name, state, *sessions):
    full = f"{tool.ORG}/{name}"
    return {
        f"repos/{full}/contents/country:us": dirs(f"state:{state}"),
        f"repos/{full}/contents/country:us/state:{state}/sessions": dirs(*sessions),
    }


class ReadOrg(unittest.TestCase):
    def test_each_repo_gives_its_state_and_session_sorted_by_repo(self):
        run = gh({**org("wy-2026", "tx-891"), **session_repo("tx-891", "tx", "891"),
                  **session_repo("wy-2026", "wy", "2026")})
        self.assertEqual(tool.read_org(STATES, run), [
            {"repo": "govbot-archive/tx-891", "state": "tx", "session": "891"},
            {"repo": "govbot-archive/wy-2026", "state": "wy", "session": "2026"},
        ])

    def test_a_moved_pairs_scraper_repo_is_skipped(self):
        run = gh({**org("ms-2025", "ms-2025-scraper"), **session_repo("ms-2025", "tx", "2025")})
        self.assertEqual([r["repo"] for r in tool.read_org(STATES, run)], ["govbot-archive/ms-2025"])

    def test_the_session_id_is_the_folder_name_not_the_repo_name(self):
        run = gh({**org("ca-20252026-special-session-1"),
                  **session_repo("ca-20252026-special-session-1", "ca", "20252026 Special Session 1")})
        self.assertEqual(tool.read_org(STATES, run)[0]["session"], "20252026 Special Session 1")

    def test_a_repo_with_two_sessions_stops_the_run(self):
        run = gh({**org("tx-891"), **session_repo("tx-891", "tx", "891", "892")})
        with self.assertRaises(SystemExit) as e:
            tool.read_org(STATES, run)
        self.assertIn("expected one session folder", str(e.exception))

    def test_a_state_not_in_jurisdictions_stops_the_run(self):
        run = gh({**org("zz-1"), **session_repo("zz-1", "zz", "1")})
        with self.assertRaises(SystemExit) as e:
            tool.read_org(STATES, run)
        self.assertIn("not in jurisdictions.yml", str(e.exception))

    def test_a_failed_call_stops_the_run_instead_of_writing_a_short_list(self):
        run = gh(org("tx-891"))  # the repo's contents answer 404
        with self.assertRaises(SystemExit):
            tool.read_org(STATES, run)

    def test_more_than_one_page_of_repos(self):
        first = [f"tx-{n}" for n in range(100)]
        answers = {f"orgs/{tool.ORG}/repos?per_page=100&page=1": (0, json.dumps([{"name": n} for n in first]), ""),
                   f"orgs/{tool.ORG}/repos?per_page=100&page=2": (0, json.dumps([{"name": "wy-2026"}]), "")}
        for n in range(100):
            answers.update(session_repo(f"tx-{n}", "tx", str(n)))
        answers.update(session_repo("wy-2026", "wy", "2026"))
        self.assertEqual(len(tool.read_org(STATES, gh(answers))), 101)


class Check(unittest.TestCase):
    def doc(self, *repos):
        return {"repos": [dict(zip(("repo", "state", "session"), r)) for r in repos]}

    def test_a_good_list(self):
        self.assertEqual(tool.problems(self.doc(("govbot-archive/tx-891", "tx", "891")), STATES), [])

    def test_two_repos_for_one_session(self):
        bad = tool.problems(self.doc(("govbot-archive/tx-891", "tx", "891"),
                                     ("govbot-archive/tx-891b", "tx", "891")), STATES)
        self.assertTrue(any("both hold tx 891" in p for p in bad), bad)

    def test_a_repo_outside_the_org_or_an_unknown_state(self):
        bad = tool.problems(self.doc(("govbot-archive/zz-1", "zz", "1"), ("govbot-data/tx-891", "tx", "891")), STATES)
        self.assertEqual(len(bad), 2, bad)

    def test_the_committed_file_is_well_formed(self):
        import yaml
        states = set(yaml.safe_load((HERE / "jurisdictions.yml").read_text())["states"])
        doc = json.loads(tool.OUT.read_text())
        self.assertEqual(tool.problems(doc, states), [])
        self.assertEqual(tool.OUT.read_text(), tool.render(doc["repos"]))


if __name__ == "__main__":
    unittest.main()
