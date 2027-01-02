#!/usr/bin/env python3
"""
Offline tests for jurisdictions.yml and jurisdictions.py (repo reorg, step 5).

    python3 test_jurisdictions.py

Nothing touches the network: every `gh api` answer is a fake.
"""

import contextlib
import importlib.util
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


tool = load("jurisdictions")
NEW = yaml.safe_load((HERE / "jurisdictions.yml").read_text())


def gh(answers):
    calls = []

    def run(full):
        calls.append(full)
        return answers.get(full, (1, "", "gh: Not Found (HTTP 404)"))
    run.calls = calls
    return run


def found(name):
    return (0, '{"full_name": "%s"}' % name, "")


class Schema(unittest.TestCase):
    def test_the_file_matches_its_schema(self):
        import json
        from jsonschema import validate
        validate(NEW, json.loads((HERE / "jurisdictions.schema.json").read_text()))

    def test_a_history_state_may_have_no_old_scraper_but_a_manual_one_must(self):
        # 2026-12: a state's one repo becomes a session pair; its scraper is renamed to the pair's,
        # so there is no old scraper left to name.
        import copy
        import json
        from jsonschema import ValidationError, validate
        schema = json.loads((HERE / "jurisdictions.schema.json").read_text())
        cfg = copy.deepcopy(NEW)
        cfg["states"]["tx"]["old_repos"] = {"status": "history", "data": "govbot-history/tx-legislation-data"}
        with self.assertRaises(ValidationError):  # without a scraper, it says which sessions the old repo holds
            validate(cfg, schema)
        cfg["states"]["tx"]["old_repos"]["sessions"] = ["90R"]
        validate(cfg, schema)
        pairs, old = tool.load_pairs(cfg)
        self.assertEqual({o for o in old if o.endswith("tx-legislation-data")}, {"govbot-history/tx-legislation-data"})
        self.assertIn("tx-90r", {p["key"] for p in pairs})
        cfg["states"]["tx"]["old_repos"]["status"] = "manual"
        with self.assertRaises(ValidationError):
            validate(cfg, schema)

    # The states still running in their one repo; each leaves this list in the commit that merges right
    # after its move to session pairs (2026-12).
    RUNNING = ""

    def test_every_state_has_its_old_repos_and_the_running_ones_are_manual(self):
        moved = load("moved")
        manual = sorted(c for c, e in NEW["states"].items() if e["old_repos"]["status"] == "manual")
        self.assertEqual(manual, self.RUNNING.split())
        for code, entry in NEW["states"].items():
            old = entry["old_repos"]
            if old["status"] == "manual":
                self.assertEqual((old["scraper"], old["data"]),
                                 (f"govbot-openstates-scrapers/{code}-legislation", f"govbot-data/{code}-legislation"))
            elif "scraper" in old:
                self.assertEqual((old["scraper"], old["data"]),
                                 (f"govbot-history/{code}-legislation-scraper", f"govbot-history/{code}-legislation-data"))
            else:
                # Moved in 2026-12: the one repo went to govbot-history under its move date (a real date, not
                # a placeholder), its scraper became a session pair's, and the state has that pair.
                self.assertTrue(moved.is_fresh_history_name(f"govbot-data/{code}-legislation", old["data"]),
                                f"{code}: old_repos.data {old['data']} isn't the move's history name")
                # It lists what the old repo holds, and here that's only sessions with their own pair,
                # so `govbot clone` leaves the old copy out (locale_generated.rs ON_REQUEST_ONLY).
                pairs = {str(s["id"]) for s in entry["sessions"]}
                self.assertTrue(old["sessions"] and set(old["sessions"]) <= pairs, code)


class Tool(unittest.TestCase):
    def config(self, **tx):
        cfg = yaml.safe_load((HERE / "jurisdictions.yml").read_text())
        cfg["states"]["tx"]["sessions"] = [{"id": "90R", **tx}]
        return cfg

    def test_pair_names(self):
        self.assertEqual(tool.pair_key("tx", "90R"), "tx-90r")
        self.assertEqual(tool.pair_key("ga", "2025_26"), "ga-2025_26")
        self.assertEqual(tool.pair_key("az", "58th-1st-regular"), "az-58th-1st-regular")
        pairs, _ = tool.load_pairs(self.config())
        tx = [p for p in pairs if p["key"] == "tx-90r"][0]
        self.assertEqual((tx["scraper_full"], tx["data_full"]),
                         ("govbot-openstates-scrapers/tx-90r-scraper", "govbot-data/tx-90r"))

    def test_session_inherits_and_overrides(self):
        pairs, _ = tool.load_pairs(self.config())
        tx = [p for p in pairs if p["key"] == "tx-90r"][0]
        self.assertEqual(tx["schedule"], NEW["states"]["tx"]["scrape_cron"])
        self.assertEqual(tx["settings"]["scrapers"], "bills votes")
        pairs, _ = tool.load_pairs(self.config(schedule="manual", scrapers="bills"))
        tx = [p for p in pairs if p["key"] == "tx-90r"][0]
        self.assertEqual((tx["schedule"], tx["settings"]["scrapers"]), ("manual", "bills"))

    def test_bad_entries_are_refused(self):
        for bad in ({"id": "90 R"}, {"id": "90R", "colour": "red"}, {"id": "90R", "schedule": "daily"},
                    {"id": "90R", "runner": "laptop"}, {"id": "90R", "scrapers": "bills; rm"}):
            cfg = self.config()
            cfg["states"]["tx"]["sessions"] = [bad]
            with self.assertRaises(SystemExit, msg=bad):
                tool.load_pairs(cfg)

    def test_a_pair_can_never_be_an_old_repo(self):
        cfg = self.config()
        cfg["orgs"]["data"] = "govbot-history"
        cfg["states"]["tx"]["old_repos"]["data"] = "govbot-history/tx-90r"
        with self.assertRaises(SystemExit):
            tool.load_pairs(cfg)

    def test_rendered_pair(self):
        pairs, _ = tool.load_pairs(self.config())
        tx = [p for p in pairs if p["key"] == "tx-90r"][0]
        with tempfile.TemporaryDirectory() as tmp:
            out = tool.render_pair(tx, tmp)
            scrape = (out["govbot-openstates-scrapers/tx-90r-scraper"] / ".github/workflows/openstates-scrape.yml").read_text()
            fmt = (out["govbot-data/tx-90r"] / ".github/workflows/format.yml").read_text()
            ext = (out["govbot-data/tx-90r"] / ".github/workflows/extract-text.yml").read_text()
        for line in ("name: OpenStates Scrape for tx 90R", "session: ${{ inputs.session || '90R' }}",
                     'scrapers: "bills votes"', "repositories: tx-90r",
                     'gh api "repos/govbot-data/tx-90r/dispatches"',
                     f'- cron: "{NEW["states"]["tx"]["scrape_cron"]}"'):
            self.assertIn(line, scrape)
        self.assertIn("SCRAPER_REPO: govbot-openstates-scrapers/tx-90r-scraper", fmt)
        self.assertIn("name: Format Data for tx 90R", fmt)
        self.assertIn('workflows: ["Format Data for tx 90R"]', ext)

    def test_manual_session_has_no_schedule(self):
        pairs, _ = tool.load_pairs(self.config(schedule="manual"))
        tx = [p for p in pairs if p["key"] == "tx-90r"][0]
        with tempfile.TemporaryDirectory() as tmp:
            out = tool.render_pair(tx, tmp)
            scrape = (out["govbot-openstates-scrapers/tx-90r-scraper"] / ".github/workflows/openstates-scrape.yml").read_text()
        self.assertNotIn("schedule:", scrape)

    def test_no_delete_code(self):
        src = (HERE / "jurisdictions.py").read_text()
        for needle in ("repo delete", '"delete"', "-X DELETE", "method=\"DELETE\"", "delete_repo",
                       "archive"):
            self.assertNotIn(needle, src)

    def test_create_only_after_a_404_and_public(self):
        calls = []
        saved = tool.run, tool.push_files
        tool.run = lambda cmd, cwd=None: calls.append(cmd) or ""
        tool.push_files = lambda *a, **k: calls.append(["push", a[0]])
        try:
            folder = Path("/nonexistent")
            redirect = gh({"govbot-data/tx-90r": found("govbot-history/tx-90r")})
            self.assertFalse(tool.create_repo("govbot-data/tx-90r", folder, set(), "d", gh_run=redirect))
            exists = gh({"govbot-data/tx-90r": found("govbot-data/tx-90r")})
            self.assertFalse(tool.create_repo("govbot-data/tx-90r", folder, set(), "d", gh_run=exists))
            self.assertEqual(calls, [], "nothing runs unless the name is a confirmed 404")
            self.assertTrue(tool.create_repo("govbot-data/tx-90r", folder, set(), "d", gh_run=gh({})))
            self.assertEqual(calls[0][:4], ["gh", "repo", "create", "govbot-data/tx-90r"])
            self.assertIn("--public", calls[0])
        finally:
            tool.run, tool.push_files = saved

    def test_a_new_data_repo_has_the_layout_marker_in_its_first_commit(self):
        # 12-30: nine data repos were created without it, so extract ran them in the old layout (originals on
        # main, no substance.jsonl). A scraper repo gets none, and update_repo never adds or changes one.
        def git(*a, cwd=None):
            return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True).stdout
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            folder = base / "rendered"
            (folder / ".github/workflows").mkdir(parents=True)
            (folder / "README.md").write_text("# a pair\n")
            (folder / ".github/workflows/format.yml").write_text("name: Format\n")
            names = ("govbot-data/tx-90r", "govbot-openstates-scrapers/tx-90r-scraper", "govbot-data/tx-89r")
            for name in names:  # what `gh repo create` leaves: an empty repo
                bare = base / f"{name}.git"; bare.parent.mkdir(parents=True, exist_ok=True)
                git("init", "-q", "--bare", "-b", "main", str(bare))
            old_repo = base / "work"  # an existing data repo made before the fix, with no marker
            old_repo.mkdir(); (old_repo / "README.md").write_text("old\n")
            git("init", "-q", "-b", "main", cwd=old_repo); git("add", "-A", cwd=old_repo)
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init", cwd=old_repo)
            git("push", "-q", str(base / "govbot-data/tx-89r.git"), "main", cwd=old_repo)
            saved = tool.GITHUB, tool.run
            tool.GITHUB = "file://" + str(base)
            tool.run = lambda cmd, cwd=None, input=None: "" if cmd[0] == "gh" else saved[1](cmd, cwd=cwd, input=input)
            try:
                self.assertTrue(tool.create_repo("govbot-data/tx-90r", folder, set(), "d", gh_run=gh({}), data=True))
                self.assertTrue(tool.create_repo("govbot-openstates-scrapers/tx-90r-scraper", folder, set(), "d",
                                                 gh_run=gh({})))
                self.assertTrue(tool.update_repo("govbot-data/tx-89r", folder, set(), data=True,
                                                 gh_run=gh({"govbot-data/tx-89r": found("govbot-data/tx-89r")})))
            finally:
                tool.GITHUB, tool.run = saved
            data, scraper, older = (base / f"{n}.git" for n in names)
            self.assertEqual(git("log", "--format=%s", "main", cwd=data).splitlines(),
                             ["Initial files from jurisdictions.yml"], "the marker is in the first commit")
            self.assertEqual(git("show", "main:.windycivi/layout", cwd=data), "two_branch\n")
            self.assertEqual(git("show", "main:README.md", cwd=data), "# a pair\n")
            self.assertNotIn(".windycivi", git("ls-tree", "--name-only", "main", cwd=scraper).split())
            self.assertNotIn(".windycivi", git("ls-tree", "--name-only", "main", cwd=older).split())
            self.assertFalse((folder / ".windycivi").exists(), "the rendered folder is left as rendered")

    def test_a_failed_first_push_is_finished_with_the_marker_by_the_next_apply(self):
        # Sartaj's review of #633: `gh repo create` worked, the first push didn't; the next apply finds the repo
        # (exists) and updates it. Its first commit must still have the marker: an empty repo has no originals.
        def git(*a, cwd=None):
            return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True).stdout
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            folder = base / "rendered"
            (folder / ".github/workflows").mkdir(parents=True)
            (folder / "README.md").write_text("# a pair\n")
            (folder / ".github/workflows/format.yml").write_text("name: Format\n")
            bare = base / "govbot-data/tx-90r.git"; bare.parent.mkdir(parents=True)
            git("init", "-q", "--bare", "-b", "main", str(bare))
            saved = tool.GITHUB, tool.run
            tool.GITHUB = "file://" + str(base)
            def run(cmd, cwd=None, input=None):
                if cmd[0] == "gh":
                    return ""
                if "push" in cmd and not failed:
                    failed.append(cmd)
                    raise subprocess.CalledProcessError(1, cmd, stderr="HTTP 500")
                return saved[1](cmd, cwd=cwd, input=input)
            failed = []
            tool.run = run
            try:
                with self.assertRaises(subprocess.CalledProcessError):
                    tool.create_repo("govbot-data/tx-90r", folder, set(), "d", gh_run=gh({}), data=True)
                self.assertEqual(git("for-each-ref", cwd=bare), "", "the first push failed: the repo is empty")
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertTrue(tool.update_repo("govbot-data/tx-90r", folder, set(), data=True,
                                                     gh_run=gh({"govbot-data/tx-90r": found("govbot-data/tx-90r")})))
            finally:
                tool.GITHUB, tool.run = saved
            self.assertEqual(git("log", "--format=%s", "main", cwd=bare).splitlines(),
                             ["Initial files from jurisdictions.yml"])
            self.assertEqual(git("show", "main:.windycivi/layout", cwd=bare), "two_branch\n")

    def test_apply_gives_the_marker_to_the_data_repo_only(self):
        made, updated = [], []
        saved = tool.create_repo, tool.update_repo, tool.moved_mod.repo_status, tool.seed_data_repo, tool.layout_warning
        tool.create_repo = lambda full, folder, old, desc, gh_run=None, data=False: made.append((full, data)) or True
        tool.update_repo = lambda full, folder, old, gh_run=None, data=False: updated.append((full, data)) or True
        tool.seed_data_repo = lambda *a, **k: True
        tool.layout_warning = lambda *a, **k: None
        saved_start, tool.start_first_scrape = tool.start_first_scrape, lambda *a, **k: True
        try:
            for status in ("missing", "exists"):  # created, then (a later apply) updated
                tool.moved_mod.repo_status = lambda full, gh_run=None: (status, "")
                with tempfile.TemporaryDirectory() as tmp:
                    cfg = Path(tmp) / "j.yml"
                    cfg.write_text(yaml.safe_dump(self.config()))
                    with contextlib.redirect_stdout(io.StringIO()):
                        tool.main(["apply", "-c", str(cfg), "-o", tmp + "/out", "--session", "tx-90r"])
        finally:
            (tool.create_repo, tool.update_repo, tool.moved_mod.repo_status, tool.seed_data_repo,
             tool.layout_warning) = saved
            tool.start_first_scrape = saved_start
        want = [("govbot-data/tx-90r", True), ("govbot-openstates-scrapers/tx-90r-scraper", False)]
        self.assertEqual(sorted(made), want)
        self.assertEqual(sorted(updated), want)

    def test_first_scrape_is_one_dispatch_tried_briefly(self):
        pair = {"scraper_full": "govbot-openstates-scrapers/tx-90r-scraper"}
        path = "repos/govbot-openstates-scrapers/tx-90r-scraper/actions/workflows/openstates-scrape.yml/dispatches"

        def api(codes):  # one answer per call: 0 = dispatched (204), else 404 (the workflow isn't registered yet)
            calls = []
            def run(args):
                calls.append(args)
                code = codes[len(calls) - 1]
                return subprocess.CompletedProcess(args, code, "", "" if code == 0 else "gh: Not Found (HTTP 404)")
            run.calls = calls
            return run
        for codes, started, n in (([0], True, 1), ([1, 1, 0], True, 3), ([1] * 5, False, 5)):
            fake, slept, out = api(codes), [], io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(tool.start_first_scrape(pair, gh=fake, sleep=slept.append), started)
            self.assertEqual(fake.calls, [["-X", "POST", path, "-f", "ref=main"]] * n)  # default inputs: none sent
            self.assertEqual(slept, [3] * (n - 1))  # 5 tries, 3 s apart, no wait after the last
            text = out.getvalue()
            if started:
                self.assertIn("started first scrape on govbot-openstates-scrapers/tx-90r-scraper: https://github.com/"
                              "govbot-openstates-scrapers/tx-90r-scraper/actions/workflows/openstates-scrape.yml", text)
            else:
                self.assertIn("⚠️  couldn't start the first scrape on govbot-openstates-scrapers/tx-90r-scraper "
                              "(gh: Not Found (HTTP 404))", text)
                self.assertIn("The repos are made; start it by hand: gh workflow run openstates-scrape.yml "
                              "-R govbot-openstates-scrapers/tx-90r-scraper --ref main", text)
            self.assertEqual(text.count("HTTP 404"), n - started)  # every failed try is shown

    SCRAPER, DATA = "govbot-openstates-scrapers/tx-90r-scraper", "govbot-data/tx-90r"
    BY_HAND = "gh workflow run openstates-scrape.yml -R govbot-openstates-scrapers/tx-90r-scraper --ref main"

    def first_scrape_run(self, status, created=(SCRAPER, DATA), command="apply", secrets=None, **tx):
        """main() on tx-90r with fake repos: `status` per repo, `created` the repos create_repo makes. Returns the
        scraper repos whose first scrape was started, and what was printed."""
        saved = (tool.create_repo, tool.update_repo, tool.moved_mod.repo_status, tool.seed_data_repo,
                 tool.layout_warning, tool.start_first_scrape)
        started, out = [], io.StringIO()
        tool.moved_mod.repo_status = lambda full, gh_run=None: (status[full], "")
        tool.create_repo = lambda full, folder, old, desc, gh_run=None, data=False: full in created
        tool.update_repo = lambda full, folder, old, gh_run=None, data=False: True
        tool.start_first_scrape = lambda pair, **k: started.append(pair["scraper_full"]) or True
        tool.seed_data_repo = lambda *a, **k: True
        tool.layout_warning = lambda *a, **k: None
        config = self.config(**tx)
        if secrets:
            config["states"]["tx"]["repo_secrets"] = secrets
        try:
            with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(out):
                cfg = Path(tmp) / "j.yml"
                cfg.write_text(yaml.safe_dump(config))
                tool.main([command, "-c", str(cfg), "-o", tmp + "/out", "--session", "tx-90r"])
        finally:
            (tool.create_repo, tool.update_repo, tool.moved_mod.repo_status, tool.seed_data_repo,
             tool.layout_warning, tool.start_first_scrape) = saved
        return started, out.getvalue()

    def test_apply_starts_the_first_scrape_of_a_pair_it_created_only(self):
        apply, scraper, data = self.first_scrape_run, self.SCRAPER, self.DATA
        new, old_pair = {scraper: "missing", data: "missing"}, {scraper: "exists", data: "exists"}
        self.assertEqual(apply(new)[0], [scraper])
        self.assertEqual(apply(old_pair)[0], [])  # an update never starts one
        self.assertEqual(apply({scraper: "missing", data: "exists"})[0], [scraper])  # data repo made earlier
        self.assertEqual(apply(new, schedule="manual")[0], [])
        self.assertEqual(apply(new, created=(data,))[0], [])  # the scraper repo wasn't made (name taken)
        started, out = apply(new, created=(scraper,))  # the data repo wasn't made: the scrape would have nowhere to go
        self.assertEqual(started, [])
        self.assertIn(f"⚠️  not starting the first scrape on {scraper}: {data} wasn't made", out)
        # plan says so, for a new pair only
        started, out = apply(new, command="plan")
        self.assertEqual(started, [])
        self.assertIn(f"on creation: would start first scrape on {scraper} (openstates-scrape.yml", out)
        self.assertNotIn("would start first scrape", apply(old_pair, command="plan")[1])
        out = apply(new, command="plan", schedule="manual")[1]
        self.assertNotIn("would start first scrape", out)
        self.assertIn("on creation: no first scrape (schedule: manual)", out)

    def test_no_first_scrape_before_a_secret_set_by_hand(self):
        # a ny-like pair (ny-2027-2028, 01-02: its key was set by hand before its first run)
        apply, scraper, new = self.first_scrape_run, self.SCRAPER, {self.SCRAPER: "missing", self.DATA: "missing"}
        started, out = apply(new, secrets=["NEW_YORK_API_KEY"])
        self.assertEqual(started, [])
        self.assertIn(f"⚠️  not starting the first scrape on {scraper}: set NEW_YORK_API_KEY on it by hand "
                      f"first (gh secret set <NAME> -R {scraper}), then: {self.BY_HAND}", out)
        started, out = apply(new, command="plan", secrets=["INDIANA_API_KEY", "USER_AGENT"])
        self.assertIn(f"on creation: no first scrape until INDIANA_API_KEY, USER_AGENT are set by hand on {scraper}; "
                      f"then: {self.BY_HAND}", out)
        self.assertNotIn("would start first scrape", out)

    def test_a_data_repo_made_after_a_halfway_apply_prints_the_hand_start(self):
        # an earlier apply made the scraper repo and stopped: this one makes the data repo; nothing is dispatched
        apply, scraper, data = self.first_scrape_run, self.SCRAPER, self.DATA
        half = {scraper: "exists", data: "missing"}
        started, out = apply(half)
        self.assertEqual(started, [])
        self.assertIn(f"ℹ️  created {data}, but {scraper} was already there, so its first scrape isn't started "
                      f"here. If it hasn't run yet, start it by hand: {self.BY_HAND}", out)
        self.assertIn(f"no first scrape started ({scraper} is already there); start it by hand: {self.BY_HAND}", apply(half, command="plan")[1])
        # with a secret set by hand (a ny-like pair), the line says to set it first
        first = f"set NEW_YORK_API_KEY on {scraper} by hand first, then: {self.BY_HAND}"
        started, out = apply(half, secrets=["NEW_YORK_API_KEY"])
        self.assertEqual(started, [])
        self.assertIn(f"ℹ️  created {data}, but {scraper} was already there, so its first scrape isn't started "
                      f"here. If it hasn't run yet, {first}", out)
        self.assertIn(f"no first scrape started ({scraper} is already there); {first}",
                      apply(half, command="plan", secrets=["NEW_YORK_API_KEY"])[1])
        self.assertNotIn("by hand", apply(half, schedule="manual")[1])
        self.assertNotIn("already there", apply(half, created=(scraper,))[1])  # the data repo wasn't made either

    def test_plan_warns_about_a_data_repo_without_the_marker(self):
        calls = []
        def fake(code, out="", err=""):
            def run(args):
                calls.append(args)
                return subprocess.CompletedProcess(args, code, out, err)
            return run
        pair = {"data_full": "govbot-data/mo-2027"}
        self.assertIsNone(tool.layout_warning(pair, fake(0, "two_branch\n")))
        self.assertEqual(calls[-1][0], "repos/govbot-data/mo-2027/contents/.windycivi/layout")
        self.assertIn("has no .windycivi/layout", tool.layout_warning(pair, fake(1, err="gh: Not Found (HTTP 404)")))
        self.assertIn("not two_branch", tool.layout_warning(pair, fake(0, "old\n")))
        self.assertIn("couldn't check", tool.layout_warning(pair, fake(1, err="HTTP 502")))
        # only for a data repo that exists: plan on a new pair asks nothing about the marker
        asked = []
        saved = tool.layout_warning, tool.moved_mod.repo_status
        tool.layout_warning = lambda p, gh=None: asked.append(p["data_full"]) or "  ⚠️  no marker"
        try:
            for status in ("missing", "exists"):
                tool.moved_mod.repo_status = lambda full, gh_run=None: (status, "")
                out = io.StringIO()
                with tempfile.TemporaryDirectory() as tmp, contextlib.redirect_stdout(out):
                    cfg = Path(tmp) / "j.yml"
                    cfg.write_text(yaml.safe_dump(self.config()))
                    tool.main(["plan", "-c", str(cfg), "-o", tmp + "/out", "--session", "tx-90r"])
                self.assertEqual("no marker" in out.getvalue(), status == "exists", status)
        finally:
            tool.layout_warning, tool.moved_mod.repo_status = saved
        self.assertEqual(asked, ["govbot-data/tx-90r"])

    def test_never_writes_to_old_repos_or_through_a_redirect(self):
        saved = tool.push_files
        pushed = []
        tool.push_files = lambda *a: pushed.append(a[0])
        try:
            old = {"govbot-data/oh-legislation"}
            with self.assertRaises(SystemExit):
                tool.update_repo("govbot-data/oh-legislation", Path("/x"), old, gh_run=gh({}))
            with self.assertRaises(SystemExit):
                tool.create_repo("govbot-data/oh-legislation", Path("/x"), old, "d", gh_run=gh({}))
            redirect = gh({"govbot-data/tx-90r": found("govbot-history/tx-90r")})
            self.assertFalse(tool.update_repo("govbot-data/tx-90r", Path("/x"), set(), gh_run=redirect))
            self.assertEqual(pushed, [])
        finally:
            tool.push_files = saved

    def test_seed_copies_one_session_with_provenance_and_never_twice(self):
        import subprocess  # noqa: F811
        def git(*a, cwd=None):
            subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True)
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            # the old (history) data repo: two sessions, one bill each, with a log
            work = base / "work-src"
            for sid in ("104th", "103rd"):
                bill = work / f"country:us/state:il/sessions/{sid}/bills/HB1"
                bill.mkdir(parents=True)
                (bill / "metadata.json").write_text('{"identifier": "HB1"}')
                (bill / "action_logs.jsonl").write_text('{"id": "a1", "first_seen": "2025-01-09"}\n')
            git("init", "-q", "-b", "main", cwd=work); git("add", "-A", cwd=work)
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "history", cwd=work)
            for name, src in (("govbot-history/il-legislation-data", work), ("govbot-data/il-104th", None)):
                bare = base / f"{name}.git"; bare.parent.mkdir(parents=True, exist_ok=True)
                if src:
                    git("clone", "-q", "--bare", str(src), str(bare))
                else:
                    git("init", "-q", "--bare", "-b", "main", str(bare))
                    seed_work = base / "work-dst"; seed_work.mkdir()
                    (seed_work / "README.md").write_text("pair")
                    git("init", "-q", "-b", "main", cwd=seed_work); git("add", "-A", cwd=seed_work)
                    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "init", cwd=seed_work)
                    git("push", "-q", str(bare), "main", cwd=seed_work)
                git("config", "uploadpack.allowFilter", "true", cwd=bare)
            # IL 104th's substance settings read an earlier scrape, which a seed has only with --raw: refused
            # before anything is pushed (the general case is tested on the 103rd)
            pair = {"data_full": "govbot-data/il-104th", "seed_from": "govbot-history/il-legislation-data",
                    "state": "il", "session": "104th", "key": "il-104th"}
            saved, saved_batch = tool.GITHUB, tool.SEED_BATCH
            tool.GITHUB = "file://" + str(base)
            tool.SEED_BATCH = 1  # the folder's two files then take two fetches: batching is exercised
            dst_bare = base / "govbot-data/il-104th.git"
            main_before = subprocess.run(["git", "rev-parse", "main"], cwd=dst_bare, capture_output=True, text=True).stdout
            try:
                with self.assertRaises(SystemExit) as e:
                    tool.seed_data_repo(pair, {"govbot-history/il-legislation-data"}, now="2026-11-28")
                self.assertIn("give --raw", str(e.exception))
                self.assertIn("nothing was pushed", str(e.exception))
                self.assertEqual(subprocess.run(["git", "rev-parse", "main"], cwd=dst_bare, capture_output=True,
                                                text=True).stdout, main_before)
                self.assertEqual(subprocess.run(["git", "for-each-ref", "refs/govbot/files", "refs/heads/files"],
                                                cwd=dst_bare, capture_output=True, text=True).stdout, "")
                pair = {**pair, "session": "103rd"}
                self.assertTrue(tool.seed_data_repo(pair, {"govbot-history/il-legislation-data"}, now="2026-11-28"))
                self.assertFalse(tool.seed_data_repo(pair, set(), now="2026-11-28"), "never seeds twice")
                with self.assertRaises(SystemExit):  # never into an old repo
                    tool.seed_data_repo({**pair, "data_full": "govbot-history/il-legislation-data"},
                                        {"govbot-history/il-legislation-data"})
            finally:
                tool.GITHUB, tool.SEED_BATCH = saved, saved_batch
            out = base / "check"
            git("clone", "-q", str(base / "govbot-data/il-104th.git"), str(out))
            self.assertTrue((out / "country:us/state:il/sessions/103rd/bills/HB1/action_logs.jsonl").is_file())
            self.assertTrue((out / "country:us/state:il/sessions/103rd/bills/HB1/substance.jsonl").is_file())
            self.assertFalse((out / "country:us/state:il/sessions/104th").exists(), "only the one session")
            seed_md = (out / "SEED.md").read_text()
            self.assertIn("govbot-history/il-legislation-data", seed_md)
            self.assertIn("(1 bills, 2 files) was copied unchanged", seed_md)  # not the built substance.jsonl
            log = (out / "country:us/state:il/sessions/103rd/bills/HB1/action_logs.jsonl").read_text()
            self.assertEqual(log, '{"id": "a1", "first_seen": "2025-01-09"}\n', "copied unchanged")

    def _seed_fixture(self, base, bills=("HB1", "HB2", "HB3"), marker=False):
        """A history data repo with one session of `bills` (plus another session) and an
        empty pair data repo, both bare under base, served as GITHUB. `marker`: the pair repo's first
        commit has the layout marker, as create_repo writes it since 12-31."""
        import subprocess
        def git(*a, cwd=None):
            return subprocess.run(["git", *a], cwd=cwd, check=True, capture_output=True, text=True).stdout
        work = base / "work-src"
        for sid in ("194th", "193rd"):
            for b in bills:
                bill = work / f"country:us/state:ma/sessions/{sid}/bills/{b}"
                (bill / "files").mkdir(parents=True)
                (bill / "metadata.json").write_text(f'{{"identifier": "{b}"}}')
                (bill / "action_logs.jsonl").write_text(f'{{"id": "{b}-a1", "first_seen": "2025-01-09"}}\n')
                (bill / "files" / f"{b}.pdf").write_bytes(b"%PDF-1.7 " + b.encode() * 40)
                if b == "HB1":  # a document fetched after the session
                    (bill / "files" / "documents").mkdir()
                    (bill / "files" / "documents" / "fiscal.htm").write_bytes(b"<html>fiscal note</html>")
        (work / "country:us/state:ma/sessions/194th/session.json").write_text("{}")
        git("init", "-q", "-b", "main", cwd=work); git("add", "-A", cwd=work)
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "history", cwd=work)
        src_bare = base / "govbot-history/ma-legislation-data.git"; src_bare.parent.mkdir(parents=True)
        git("clone", "-q", "--bare", str(work), str(src_bare))
        dst_bare = base / "govbot-data/ma-194th.git"; dst_bare.parent.mkdir(parents=True)
        git("init", "-q", "--bare", "-b", "main", str(dst_bare))
        init = base / "work-dst"; init.mkdir()
        (init / "README.md").write_text("pair")
        if marker:
            (init / ".windycivi").mkdir(); (init / ".windycivi/layout").write_text("two_branch\n")
        git("init", "-q", "-b", "main", cwd=init); git("add", "-A", cwd=init)
        git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "Initial files from jurisdictions.yml", cwd=init)
        git("push", "-q", str(dst_bare), "main", cwd=init)
        for bare in (src_bare, dst_bare):
            git("config", "uploadpack.allowFilter", "true", cwd=bare)
        pair = {"data_full": "govbot-data/ma-194th", "seed_from": "govbot-history/ma-legislation-data",
                "state": "ma", "session": "194th", "key": "ma-194th"}
        rel = "country:us/state:ma/sessions/194th"
        tree = lambda bare, ref: git("rev-parse", f"{ref}:{rel}", cwd=bare).strip()
        log = lambda: git("log", "--format=%s", "main", cwd=dst_bare).splitlines()
        return pair, git, src_bare, dst_bare, tree, log

    def test_big_seed_goes_in_parts_and_a_failed_part_is_finished_by_running_again(self):
        import subprocess
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            pair, git, src_bare, dst_bare, tree, log = self._seed_fixture(base)
            saved = tool.GITHUB, tool.SEED_PUSH_BYTES, tool.run
            tool.GITHUB, tool.SEED_PUSH_BYTES = "file://" + str(base), 1  # every bill its own part
            pushes = []
            def failing_run(cmd, cwd=None, input=None):
                if "push" in cmd:
                    pushes.append(cmd)
                    if len(pushes) == 3:  # after the layout marker and part 1, the second part's push fails once
                        raise subprocess.CalledProcessError(1, cmd, stderr="HTTP 400")
                return saved[2](cmd, cwd=cwd, input=input)
            tool.run = failing_run
            try:
                with self.assertRaises(subprocess.CalledProcessError):
                    tool.seed_data_repo(pair, set(), now="2026-11-28")
                self.assertEqual(log()[0], "Seed part 1/3: country:us/state:ma/sessions/194th "
                                           "(1 bills, HB1 to HB1) from govbot-history/ma-legislation-data@"
                                 + git("rev-parse", "main", cwd=src_bare)[:8])
                # running again finishes it: parts 2 and 3, then the last commit with SEED.md
                self.assertTrue(tool.seed_data_repo(pair, set(), now="2026-11-28"))
                self.assertFalse(tool.seed_data_repo(pair, set(), now="2026-11-28"), "never seeds twice")
            finally:
                tool.GITHUB, tool.SEED_PUSH_BYTES, tool.run = saved
            subjects = log()
            self.assertEqual([x.split(":")[0] for x in subjects[1:4]],
                             ["Seed part 3/3", "Seed part 2/3", "Seed part 1/3"])
            self.assertTrue(subjects[0].startswith("Seed country:us/state:ma/sessions/194th from "))
            self.assertTrue(subjects[4].startswith("Fresh repo: originals in refs/govbot/files"), subjects)
            self.assertEqual(len(subjects), 6, subjects)
            self.assertEqual(git("show", "main:.windycivi/layout", cwd=dst_bare), "two_branch\n")
            # every file of the session, unchanged: originals on files, the rest on main; and no original on
            # main in any commit
            rel = "country:us/state:ma/sessions/194th"
            ls = lambda bare, ref: dict(row.split("\t", 1)[::-1] for row in git(
                "ls-tree", "-r", "--format=%(objectname)\t%(path)", ref, "--", rel, cwd=bare).splitlines())
            history, main, files = ls(src_bare, "main"), ls(dst_bare, "main"), ls(dst_bare, "refs/govbot/files")
            self.assertEqual({p: o for p, o in history.items() if "/files/" in p}, files)
            self.assertEqual({p: o for p, o in history.items() if "/files/" not in p},
                             {p: o for p, o in main.items() if not p.endswith("/substance.jsonl")})
            self.assertEqual(sorted(p for p in main if p.endswith("/substance.jsonl")),
                             [f"{rel}/bills/{b}/substance.jsonl" for b in ("HB1", "HB2", "HB3")])
            self.assertFalse([p for p in git("log", "--format=", "--name-only", "main", cwd=dst_bare).split() if "/files/" in p])
            self.assertIn("README.md", git("ls-tree", "--name-only", "refs/govbot/files", cwd=dst_bare).split())
            readme = git("show", "refs/govbot/files:README.md", cwd=dst_bare)
            self.assertNotIn("before they moved here", readme)  # a seeded repo's originals were never on main
            self.assertIn("files/documents/", readme)  # HB1 has a document
            self.assertEqual(git("rev-list", "--max-parents=0", "refs/govbot/files", cwd=dst_bare).count("\n"), 1)
            self.assertNotEqual(subprocess.run(["git", "merge-base", "refs/govbot/files", "main"], cwd=dst_bare).returncode,
                                0, "files shares no history with main")
            self.assertEqual(git("for-each-ref", "refs/heads/files", cwd=dst_bare), "")  # no branch: the ref only

    def test_seed_into_a_repo_created_with_the_marker_adds_no_second_one(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            pair, git, src_bare, dst_bare, tree, log = self._seed_fixture(base, marker=True)
            saved = tool.GITHUB
            tool.GITHUB = "file://" + str(base)
            try:
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertTrue(tool.seed_data_repo(pair, set(), now="2026-12-31"))
            finally:
                tool.GITHUB = saved
            subjects = log()
            self.assertEqual(len(subjects), 2, subjects)
            self.assertTrue(subjects[0].startswith("Seed country:us/state:ma/sessions/194th from "), subjects)
            self.assertEqual(subjects[1], "Initial files from jurisdictions.yml")
            self.assertEqual(git("show", "main:.windycivi/layout", cwd=dst_bare), "two_branch\n")
            self.assertTrue(git("for-each-ref", "refs/govbot/files", cwd=dst_bare).strip())

    def test_seed_never_finishes_into_a_folder_something_else_wrote(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            pair, git, src_bare, dst_bare, tree, log = self._seed_fixture(base)
            work = base / "scraped"
            git("clone", "-q", str(dst_bare), str(work))
            (work / "country:us/state:ma/sessions/194th/bills/HB9").mkdir(parents=True)
            (work / "country:us/state:ma/sessions/194th/bills/HB9/metadata.json").write_text("{}")
            git("add", "-A", cwd=work)
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "Automated OpenStates data update", cwd=work)
            git("push", "-q", "origin", "main", cwd=work)
            saved = tool.GITHUB
            tool.GITHUB = "file://" + str(base)
            try:
                self.assertFalse(tool.seed_data_repo(pair, set(), now="2026-11-28"))
            finally:
                tool.GITHUB = saved
            self.assertEqual(log()[0], "Automated OpenStates data update")

    def test_a_seed_stopped_and_then_committed_over_is_an_error(self):
        # a part's push fails, then extract (or a scrape) commits to main before seed runs again
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            pair, git, src_bare, dst_bare, tree, log = self._seed_fixture(base)
            saved = (tool.GITHUB, tool.SEED_PUSH_BYTES, tool.commit_and_push)
            tool.GITHUB, tool.SEED_PUSH_BYTES = "file://" + str(base), 1  # one bill per part
            parts = []
            def failing(repo, message):
                if message.startswith(tool.SEED_PART):
                    parts.append(message)
                    if len(parts) == 2:
                        raise SystemExit("push refused")
                saved[2](repo, message)
            tool.commit_and_push = failing
            try:
                with self.assertRaises(SystemExit):
                    tool.seed_data_repo(pair, set(), now="2026-11-28")
            finally:
                tool.commit_and_push = saved[2]
            self.assertTrue(log()[0].startswith(tool.SEED_PART), log())
            work = base / "extracted"
            git("clone", "-q", str(dst_bare), str(work))
            md = work / "country:us/state:ma/sessions/194th/bills/HB1/metadata.json"
            md.write_text('{"identifier": "HB1", "_processing": {"text_extraction_latest_update": "x"}}')
            git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qam", "Extract text", cwd=work)
            git("push", "-q", "origin", "main", cwd=work)
            main = git("rev-parse", "main", cwd=dst_bare)
            try:
                with self.assertRaises(SystemExit) as e:
                    tool.seed_data_repo(pair, set(), now="2026-11-28")
            finally:
                tool.GITHUB, tool.SEED_PUSH_BYTES = saved[:2]
            self.assertIn("a seed stopped after \"Seed part 1/", str(e.exception))
            self.assertIn("1 commit(s) came after it", str(e.exception))
            self.assertIn("run seed again", str(e.exception))
            self.assertEqual(git("rev-parse", "main", cwd=dst_bare), main, "nothing pushed")

    def test_seed_flag_is_read_from_the_file(self):
        pairs, _ = tool.load_pairs(NEW)
        seeded = sorted(p["key"] for p in pairs if p["seed_from"])
        # The catch-up pairs whose session no old data repo holds (HI 2025, NJ 221) start empty
        # (MO 2025S1 and MO 2025 did too, until they were archived). DE 153, SC 2025-2026 and VA 2026S1
        # were seeded too, until they were archived.
        self.assertEqual(seeded, ["ak-34", "ca-20252026", "ia-2025-2026", "il-104th",
                                  "ma-194th", "nc-2025", "ne-109", "nh-2026", "ny-2025-2026",
                                  "pr-2025-2028", "ri-2026", "wi-2025"])
        self.assertTrue(all(p["seed_from"].startswith("govbot-history/") for p in pairs if p["seed_from"]))

    def test_apply_needs_named_sessions(self):
        with self.assertRaises(SystemExit):
            tool.main(["apply"])


class Patches(unittest.TestCase):
    """patch: (our fix, going back once upstream releases it) and local_reason: (on Ida for good).
    Built on made-up sessions, so moving a real one between stages doesn't fail a test."""
    IMAGE = "ghcr.io/govbot-openstates-scrapers/openstates-scrapers@sha256:" + "a" * 64

    def entry(self, **over):
        p = {"stage": "running-patched", "fixes": "NJ statute citations (Codification column)",
             "fork_branch": "tamara-builds/openstates-scrapers:fix/nj-codification-citations",
             "fix_commit": "1a2b3c4d5", "base_upstream": "ca6b4f69b", "since": "2027-01-02"}
        p.update(over)
        return {k: v for k, v in p.items() if v is not None}

    def tx(self, patch=None, **sess):
        cfg = yaml.safe_load((HERE / "jurisdictions.yml").read_text())
        s = {"id": "90R", "docker_image": self.IMAGE, **sess}
        if patch is not None:
            s["patch"] = patch
        cfg["states"]["tx"]["sessions"] = [s]
        return cfg

    def pair(self, cfg, key="tx-90r"):
        pairs, _ = tool.load_pairs(cfg)
        return [p for p in pairs if p["key"] == key][0]

    def readme(self, pair):
        with tempfile.TemporaryDirectory() as tmp:
            out = tool.render_pair(pair, tmp)
            return (out[pair["data_full"]] / "README.md").read_text()

    def test_every_session_readme_matches_its_entry(self):
        pairs, _ = tool.load_pairs(NEW)
        for pair in pairs:
            with self.subTest(pair["key"]):
                p, text = pair["patch"], self.readme(pair)
                self.assertNotIn("✏️", text)
                shown = bool(p) and p["stage"] in tool.PATCH_ON_OUR_IMAGE
                self.assertEqual("## Where this data comes from" in text, shown)
                if not shown:
                    self.assertIn("so the clone above already has them.\n\n---\n", text)  # as before patches
                    continue
                fork = p["fork_branch"].split(":")[0]
                self.assertIn(f"https://github.com/{fork}/commit/{p['fix_commit']}", text)
                self.assertIn(pair["settings"]["docker_image"], text)
                for key, kind in (("our_issue", "issues"), ("our_pr", "pull")):
                    if key in p:
                        repo, number = p[key].split("#")
                        self.assertIn(f"https://github.com/{repo}/{kind}/{number}", text)
                self.assertIn("[PROVENANCE.md](PROVENANCE.md)", text)

    def test_notice_only_while_our_image_is_published(self):
        for stage, image, shown in (("test", None, False), ("running-patched", self.IMAGE, True),
                                    ("upstream", self.IMAGE, True), ("watching", self.IMAGE, True),
                                    ("back", None, False)):
            cfg = self.tx(self.entry(stage=stage, our_issue="openstates/issues#1", our_pr="openstates/openstates-scrapers#2"))
            if image is None:
                del cfg["states"]["tx"]["sessions"][0]["docker_image"]
            text = self.readme(self.pair(cfg))
            self.assertEqual("Where this data comes from" in text, shown, stage)
        text = self.readme(self.pair(self.tx(self.entry(fixes="reads the\n  Codification column"))))
        self.assertIn("**At OpenStates:** not sent yet.", text)
        self.assertIn("**The fix:** Reads the Codification column.", text)
        self.assertIn("[`tamara-builds/openstates-scrapers` commit `1a2b3c4d5`]"
                      "(https://github.com/tamara-builds/openstates-scrapers/commit/1a2b3c4d5)", text)
        self.assertIn("/openstates-scrapers/tree/fix/nj-codification-citations)", text)

    def test_unquoted_values_are_refused(self):
        import datetime
        for over in ({"since": datetime.date(2027, 1, 2)}, {"base_upstream": 1234567}, {"fix_commit": 1234567}):
            with self.assertRaises(SystemExit, msg=over) as e:
                tool.load_pairs(self.tx(self.entry(**over)))
            self.assertIn("must be quoted text", str(e.exception))

    def test_bad_patch_entries_are_refused(self):
        default = {"docker_image": None}
        bad = [
            (self.entry(colour="red"), {}),
            (self.entry(fixes=None), {}),
            ({**self.entry(), "fixes": None}, {}),                                # `fixes:` with nothing after it
            ({**self.entry(), "fix_commit": ""}, {}),
            (self.entry(fix_commit=None), {}),                                    # the image's commit is required
            (self.entry(fix_commit="ma-api-scraper"), {}),
            (self.entry(stage="merged"), {}),
            (self.entry(stage="upstream"), {}),                                   # our issue comes first
            (self.entry(stage="watching", our_issue="openstates/issues#1"), {}),  # watching needs the PR
            (self.entry(fork_branch="tamara-builds/openstates-scrapers"), {}),    # no branch
            (self.entry(base_upstream="main"), {}),
            (self.entry(since="Jan 2"), {}),
            (self.entry(since="2026-12-32"), {}),                                 # the pattern's shape, not a date
            (self.entry(our_issue="#1469"), {}),
            (self.entry(fixes="  "), {}),
            (self.entry(), default),                                              # published, on OpenStates' image
            (self.entry(), {"docker_image": "ghcr.io/x/openstates:nj-fix"}),      # a tag, not a digest
            (self.entry(), {"docker_image": "ghcr.io/someone/thing@sha256:" + "a" * 64}),  # not our package
            (self.entry(), {"docker_image": self.IMAGE + "\n"}),                  # a line break empties the files
            (self.entry(stage="test"), {}),                                       # test publishes nothing
            (self.entry(checked="2027-01-04"), {}),                               # checked: all three go together
            (self.entry(checked_commit="1a2b3c4d5", checked_notes="n.md"), {}),
            (self.entry(checked="2027-01-32", checked_commit="1a2b3c4d5", checked_notes="n.md"), {}),
            (self.entry(checked="2027-01-04", checked_commit="main", checked_notes="n.md"), {}),
            (self.entry(checked="2027-01-04", checked_commit="1a2b3c4d5", checked_notes=" "), {}),
            (self.entry(stage="back", our_issue="openstates/issues#1",
                        our_pr="openstates/openstates-scrapers#2"), {}),          # back = default image
            ("running-patched", {}),                                              # not a mapping
        ]
        for patch, sess in bad:
            cfg = self.tx(patch)
            for k, v in sess.items():
                if v is None:
                    del cfg["states"]["tx"]["sessions"][0][k]
                else:
                    cfg["states"]["tx"]["sessions"][0][k] = v
            with self.assertRaises(SystemExit, msg=(patch, sess)):
                tool.load_pairs(cfg)

    CHECKED = {"checked": "2027-01-04", "checked_commit": "1a2b3c4d5", "checked_notes": "claude-chats/nj-checked.md"}

    def test_a_checked_record_is_kept(self):
        # Tamara, 01-01: "checked" (judged by hand) replaced 3 clean days; the state auditor reads the record.
        p = self.pair(self.tx(self.entry(**self.CHECKED)))["patch"]  # its own (tx), not the file's first record
        self.assertEqual({k: p[k] for k in self.CHECKED}, self.CHECKED)
        cfg = self.tx(self.entry(stage="test", **self.CHECKED))  # test: nothing live to check yet
        cfg["states"]["tx"]["sessions"][0]["docker_image"] = cfg["defaults"]["docker_image"]
        with self.assertRaises(SystemExit) as e:
            tool.load_pairs(cfg)
        self.assertIn("stage test can't be checked", str(e.exception))

    def test_our_image_needs_an_entry(self):
        cfg = self.tx()  # our package, pinned, but no patch: (e.g. the entry deleted, the image left)
        with self.assertRaises(SystemExit) as e:
            tool.load_pairs(cfg)
        self.assertIn("no patch entry", str(e.exception))

    def test_the_schema_agrees(self):
        import copy
        import datetime
        import json
        from jsonschema import ValidationError, validate
        schema = json.loads((HERE / "jurisdictions.schema.json").read_text())
        good = self.tx(self.entry(stage="watching", our_issue="openstates/issues#1",
                                  our_pr="openstates/openstates-scrapers#2"), runner="self-hosted")
        validate(good, schema)
        checked = copy.deepcopy(good)
        checked["states"]["tx"]["sessions"][0]["patch"].update(self.CHECKED)
        validate(checked, schema)
        for change in ({"our_pr": None}, {"fix_commit": None}, {"fix_commit": "main"}, {"stage": "merged"},
                       {"colour": "red"}, {"since": "2027-1-2"}, {"since": datetime.date(2027, 1, 2)},
                       {"fork_branch": "no-branch"}, {"base_upstream": "HEAD"}, {"fixes": "  "},
                       {"checked": "2027-01-04"}, {"checked_notes": "n.md"}, {"checked_commit": "1a2b3c4"},
                       {**self.CHECKED, "checked": "4 Jan"}, {**self.CHECKED, "checked_commit": "main"},
                       {**self.CHECKED, "checked_notes": " "}, {**self.CHECKED, "stage": "test"}):
            cfg = copy.deepcopy(good)
            p = cfg["states"]["tx"]["sessions"][0]["patch"]
            for k, v in change.items():
                p.pop(k) if v is None else p.__setitem__(k, v)
            with self.assertRaises(ValidationError, msg=change):
                validate(cfg, schema)
        for reason in ("", "  "):
            cfg = copy.deepcopy(good)
            cfg["states"]["tx"]["sessions"][0]["local_reason"] = reason
            with self.assertRaises(ValidationError):
                validate(cfg, schema)
            with self.assertRaises(SystemExit):  # Python too
                tool.load_pairs(cfg)

    def test_every_ida_session_says_why(self):
        cfg = self.tx(runner="self-hosted")
        del cfg["states"]["tx"]["sessions"][0]["docker_image"]
        with self.assertRaises(SystemExit):  # neither a local_reason nor a patch
            tool.load_pairs(cfg)
        cfg["states"]["tx"]["sessions"][0]["local_reason"] = "the state's FTP server resets GitHub's runners"
        self.assertEqual(self.pair(cfg)["settings"]["local_reason"], "the state's FTP server resets GitHub's runners")
        self.assertIsNone(self.pair(cfg)["patch"])
        patched = self.tx(self.entry(), runner="self-hosted")  # a patch alone is enough: it's going back
        self.assertEqual(self.pair(patched)["patch"]["stage"], "running-patched")
        cfg = self.tx(local_reason="runs over 6 h")  # on GitHub's runner: the reason is wrong
        del cfg["states"]["tx"]["sessions"][0]["docker_image"]
        with self.assertRaises(SystemExit):
            tool.load_pairs(cfg)

    def fl(self, **sess):
        """Florida with a state-level local_reason, as in jurisdictions.yml, and one made-up session."""
        cfg = yaml.safe_load((HERE / "jurisdictions.yml").read_text())
        cfg["states"]["fl"].update(runner="self-hosted", local_reason="runs outlast GitHub's 6-hour limit")
        cfg["states"]["fl"]["sessions"] = [{"id": "2099", **sess}]
        return cfg

    def test_a_states_reason_is_read_by_its_ida_sessions_only(self):
        self.assertTrue(self.pair(self.fl(), "fl-2099")["settings"]["local_reason"])
        self.assertTrue(self.pair(self.fl(runner="self-hosted"), "fl-2099")["settings"]["local_reason"])
        for runner in ("github", "proxy"):  # trying GitHub's runner again: loads, without the state's reason
            pair = self.pair(self.fl(runner=runner), "fl-2099")
            self.assertEqual(pair["settings"]["runner"], runner)
            self.assertNotIn("local_reason", pair["settings"])
        patched = self.pair(self.fl(docker_image=self.IMAGE, patch=self.entry()), "fl-2099")
        self.assertNotIn("local_reason", patched["settings"])  # a patch is going back, not staying
        cfg = self.fl()
        cfg["states"]["fl"]["runner"] = "github"  # the state's own reason, on GitHub's runner: still wrong
        with self.assertRaises(SystemExit):
            tool.load_pairs(cfg)
        with self.assertRaises(SystemExit):  # the session's own reason off Ida: wrong too
            tool.load_pairs(self.fl(runner="github", local_reason="x"))

    def test_apply_warns_without_provenance(self):
        calls = []

        def gh(code, err=""):
            def run(args):
                calls.append(args)
                return subprocess.CompletedProcess(args, code, "", err)
            return run
        pair = self.pair(self.tx(self.entry()))
        self.assertIn("has no PROVENANCE.md", tool.provenance_warning(pair, gh(1, "gh: Not Found (HTTP 404)")))
        self.assertEqual(calls[-1][0], "repos/govbot-data/tx-90r/contents/PROVENANCE.md")
        self.assertIsNone(tool.provenance_warning(pair, gh(0)))
        self.assertIn("couldn't check", tool.provenance_warning(pair, gh(1, "HTTP 502")))
        cfg = self.tx(runner="self-hosted", local_reason="x")
        del cfg["states"]["tx"]["sessions"][0]["docker_image"]
        n = len(calls)
        self.assertIsNone(tool.provenance_warning(self.pair(cfg), gh(1, "HTTP 404")))  # no notice, no link
        self.assertEqual(len(calls), n)

    def test_an_empty_rendered_file_stops_the_render(self):
        pair = self.pair(self.tx(self.entry()))
        pair["settings"]["docker_image"] += "\n"  # past load_pairs' check, straight to the renderer
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(SystemExit) as e:
                tool.render_pair(pair, tmp)
        self.assertIn("rendered empty", str(e.exception))


class WorkList(unittest.TestCase):
    """work_list.py: the P2P work list from jurisdictions.yml + volunteers.yml."""

    work = load("work_list")
    NOW = __import__("datetime").datetime(2026, 12, 5, tzinfo=__import__("datetime").timezone.utc)
    KEY_A = "ed25519:GEDVbtEw3UMWchy9u1fTrttj+61cd6SzUVllTebAA3I="
    KEY_B = "ed25519:" + "B" * 42 + "A="

    def vol(self, **over):
        v = yaml.safe_load((HERE / "volunteers.example.yml").read_text())
        v.update(over)
        return v

    def schema(self, name):
        import json
        return json.loads((HERE / name).read_text())

    def test_volunteer_files_match_their_schema(self):
        from jsonschema import validate
        for name in ("volunteers.yml", "volunteers.example.yml"):
            validate(yaml.safe_load((HERE / name).read_text()), self.schema("volunteers.schema.json"))

    def test_output_matches_the_work_schema(self):
        from jsonschema import validate
        out = self.work.build(NEW, self.vol(), self.NOW)
        validate(out, self.schema("../../schemas/govbot.p2p.work.schema.json"))
        self.assertEqual([j["id"] for j in out["jobs"]], ["ar-2027", "mt-2027"])
        ar = out["jobs"][0]
        self.assertEqual((ar["state"], ar["session"], ar["scrapers"], ar["rpm"]), ("ar", "2027", ["bills"], 30))
        self.assertEqual(out["jobs"][1]["rpm"], 60)  # the default where there is no override
        self.assertEqual(ar["source_hosts"], ["www.arkleg.state.ar.us"])
        self.assertEqual((out["subject"], out["issued_at"], out["expires_at"]),
                         ("work", "2026-12-05T00:00:00Z", "2026-12-07T00:00:00Z"))

    def test_only_delegated_pairs_and_sorted_unique_keys(self):
        v = self.vol(volunteers=[
            {"name": "b", "key": self.KEY_B, "jobs": ["ar-2027"]},
            {"name": "a", "key": self.KEY_A, "jobs": ["ar-2027"]},
        ])
        out = self.work.build(NEW, v, self.NOW)
        self.assertEqual([j["id"] for j in out["jobs"]], ["ar-2027"])
        self.assertEqual(out["jobs"][0]["delegates"], sorted([self.KEY_A, self.KEY_B]))
        self.assertEqual(self.work.build(NEW, self.vol(volunteers=[]), self.NOW)["jobs"], [])

    def test_scrapers_come_from_jurisdictions_yml(self):
        # IA's pair runs the state's "bills votes"; TX 90R runs bills only until its session opens.
        hosts = dict(self.vol()["source_hosts"], **{"ia": ["www.legis.iowa.gov"]})
        iowa = self.work.build(NEW, self.vol(jobs={}, source_hosts=hosts, volunteers=[{"name": "a", "key": self.KEY_A, "jobs": ["ia-2025-2026"]}]), self.NOW)
        self.assertEqual(iowa["jobs"][0]["scrapers"], ["bills", "votes"])
        tx = self.work.build(NEW, self.vol(jobs={}, volunteers=[{"name": "a", "key": self.KEY_A, "jobs": ["tx-90r"]}]), self.NOW)
        self.assertEqual(tx["jobs"][0]["scrapers"], ["bills"])

    def test_every_job_meets_govbots_rules(self):
        out = self.work.build(NEW, self.vol(), self.NOW)
        for job in out["jobs"]:
            self.work.check_job(job)  # raises if govbot would refuse it
        bad = dict(out["jobs"][0], image="openstates/scrapers:latest")
        with self.assertRaises(SystemExit) as e:
            self.work.check_job(bad)
        self.assertIn("would be refused by govbot", str(e.exception))

    def test_a_time_without_an_offset_is_utc(self):
        naive = self.NOW.replace(tzinfo=None)
        self.assertEqual(self.work.build(NEW, self.vol(), naive)["issued_at"], "2026-12-05T00:00:00Z")

    def test_sequence_grows_with_time(self):
        later = self.NOW + __import__("datetime").timedelta(minutes=1)
        self.assertGreater(self.work.build(NEW, self.vol(), later)["sequence"], self.work.build(NEW, self.vol(), self.NOW)["sequence"])
        self.assertEqual(self.work.build(NEW, self.vol(), self.NOW, sequence=7)["sequence"], 7)

    def test_bad_inputs_are_refused(self):
        cases = {
            "not a session pair": self.vol(volunteers=[{"name": "a", "key": self.KEY_A, "jobs": ["zz-1999"]}]),
            "pinned by digest": self.vol(image="openstates/scrapers:latest"),
            "validity_hours": self.vol(validity_hours=200),
            "ed25519:<base64": self.vol(volunteers=[{"name": "a", "key": "ed25519:short=", "jobs": []}]),
            "listed twice": self.vol(volunteers=[{"name": "a", "key": self.KEY_A, "jobs": []},
                                                 {"name": "b", "key": self.KEY_A, "jobs": []}]),
            "unknown fields": self.vol(jobs={"ar-2027": {"fastmode": True}}),
            "jobs: zz-1": self.vol(jobs={"zz-1": {"rpm": 1}}),
            "job_defaults needs": self.vol(job_defaults={"rpm": 60}),
            "the only image govbot runs": self.vol(image="ghcr.io/x/scrapers@sha256:" + "a" * 64),
            "platform must be": self.vol(platform="windows/amd64"),
            "cpus must be": self.vol(job_defaults={**self.vol()["job_defaults"], "cpus": 0}),
            "jobs.ar-2027: memory_mb": self.vol(jobs={"ar-2027": {"memory_mb": 10**6}}),
            "needs source_hosts.ar": self.vol(source_hosts={"mt": ["bills.legmt.gov"]}),
            "lowercase host names": self.vol(source_hosts={"ar": ["Evil Host"], "mt": ["bills.legmt.gov"]}),
        }
        for want, v in cases.items():
            with self.subTest(want):
                with self.assertRaises(SystemExit) as e:
                    self.work.build(NEW, v, self.NOW)
                self.assertIn(want, str(e.exception))

    def test_a_pair_on_a_custom_image_is_not_offered(self):
        import copy
        cfg = copy.deepcopy(NEW)
        for sess in cfg["states"]["ar"]["sessions"]:
            if str(sess["id"]) == "2027":  # one of our patched images: a ghcr.io image needs a patch entry
                sess["docker_image"] = "ghcr.io/govbot-openstates-scrapers/openstates-scrapers@sha256:" + "b" * 64
                sess["patch"] = {"stage": "running-patched", "fixes": "x", "since": "2027-01-02",
                                 "fork_branch": "tamara-builds/openstates-scrapers:x",
                                 "fix_commit": "1a2b3c4", "base_upstream": "ca6b4f6"}
        with self.assertRaises(SystemExit) as e:
            self.work.build(cfg, self.vol(), self.NOW)
        self.assertIn("not the pinned", str(e.exception))


if __name__ == "__main__":
    unittest.main(verbosity=2)
