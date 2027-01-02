#!/usr/bin/env python3
"""Offline tests for govbot extract in a fresh repo (two-branch mode): scripts/save.sh, and extract end to end
against a made-up state site, with the data repo on a local server that allows partial fetches (as GitHub does).

    cd actions/extract && python3 -m unittest test_two_branch

Needs extract's packages and jq; the substance builder also needs jsonschema (SUBSTANCE_PYTHON can name another
Python that has it).
"""
import hashlib
import http.server
import signal
import time
from datetime import datetime
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
from utils import files_branch as fb  # noqa: E402
from utils.text_extraction import create_safe_filename  # noqa: E402

ST, SESS = "fl", "2027"
BILLS = f"country:us/state:{ST}/sessions/{SESS}/bills"
ENV = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.org",
       "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.org"}
SAVE = HERE / "scripts" / "save.sh"
MADE_BY = "govbot substance builder 0123456789ab (run https://github.com/o/r/actions/runs/1)"


def git(cwd, *a, check=True):
    r = subprocess.run(["git", "-C", str(cwd), *a], capture_output=True, text=True, env={**os.environ, **ENV})
    if check and r.returncode:
        raise RuntimeError(f"git {a}: {r.stderr}")
    return r.stdout.strip()


def write(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


def xml(words):
    return f"<?xml version='1.0'?><bill><text>{words} " + "in more than a few words, " * 8 + "</text></bill>"


class Repo:
    """A fresh repo on a local server: main with two bills' data, `files` with HB1's first version."""

    def __init__(self, root: Path, site: str):
        self.root, self.site = root, site
        self.bare = root / "srv" / "fl-2027.git"
        src = root / "src"
        git(root, "init", "-q", "-b", "main", str(src))
        write(src / "README.md", "# Florida: 2027 Regular Session\n")
        write(src / ".windycivi" / "layout", "two_branch\n")
        for b in ("HB1", "HB2"):
            versions = [{"note": "Introduced", "date": "2027-01-10",
                         "links": [{"url": f"{site}/{b}.xml", "media_type": "text/xml"}]}]
            if b == "HB1":  # extracted by an earlier run: on files, never asked for again (the site has no copy)
                versions.insert(0, {"note": "Filed", "date": "2027-01-02",
                                    "links": [{"url": f"{site}/{b}-filed.xml", "media_type": "text/xml"}]})
            write(src / BILLS / b / "metadata.json", json.dumps(
                {"identifier": b, "title": f"A made-up bill {b}", "abstracts": [], "subject": [], "documents": [],
                 "versions": versions}, indent=2))
        git(src, "add", "-A")
        git(src, "commit", "-qm", "data")
        git(root, "init", "-q", "--bare", "-b", "main", str(self.bare))
        git(self.bare, "config", "uploadpack.allowFilter", "true")
        git(self.bare, "config", "uploadpack.allowAnySHA1InWant", "true")
        git(src, "push", "-q", str(self.bare), "main")
        files = root / "files-src"
        git(root, "init", "-q", "-b", "files", str(files))
        write(files / "README.md", "# Florida: 2027 Regular Session: originals\n")
        self.filed = create_safe_filename(f"{site}/HB1-filed.xml", "Filed", "xml")
        write(files / BILLS / "HB1" / "files" / self.filed, xml("The filed text"))
        write(files / BILLS / "HB1" / "files" / self.filed.replace(".xml", "_extracted.txt"), "The filed text\n")
        git(files, "add", "-A")
        git(files, "commit", "-qm", "originals")
        git(files, "push", "-q", str(self.bare), f"files:{fb.REF}")
        self.url = f"file://{self.bare}"

    def checkout(self, name="ws"):
        """As the new templates check out: main only, depth 1."""
        ws = self.root / name
        git(self.root, "clone", "-q", "--depth", "1", "--branch", "main", self.url, str(ws))
        git(ws, "config", "user.name", "GitHub Action")
        git(ws, "config", "user.email", "action@github.com")
        return ws

    def tree(self, rev):
        out = git(self.bare, "ls-tree", "-r", "--format=%(objectname)\t%(path)", rev)
        return dict(row.split("\t", 1)[::-1] for row in out.splitlines())

    def show(self, rev, path):
        return subprocess.run(["git", "-C", str(self.bare), "show", f"{rev}:{path}"], capture_output=True).stdout


class Site:
    """A made-up state site: serves the bills' XML and counts every request."""

    def __init__(self):
        self.asked = []
        self.on_get = None  # called with each path before it's served (another writer acting meanwhile)
        pages = {"/HB1.xml": xml("HB1 as introduced"), "/HB2.xml": xml("HB2 as introduced"),
                 "/HB1-v2.xml": xml("HB1 as amended"), "/HB2-v2.xml": xml("HB2 as amended")}
        site = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                site.asked.append(self.path)
                if site.on_get:
                    site.on_get(self.path)
                body = pages.get(self.path)
                self.send_response(200 if body else 404)
                self.send_header("Content-Type", "text/xml")
                self.end_headers()
                if body:
                    self.wfile.write(body.encode())

            def log_message(self, *a):
                pass

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.httpd.server_address[1]}"

    def close(self):
        self.httpd.shutdown()


SAVE_MERGE = "🔄 Auto-merge: kept scraper data + extraction metadata + substance"  # save.sh's merge message


def save(ws, view, **env):
    return subprocess.run(["bash", str(SAVE), "--state", ST, "--view", str(view)], cwd=ws, capture_output=True,
                          text=True, env={**os.environ, **env})


class SaveScript(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.repo = Repo(self.root, "https://example.org")
        self.ws = self.repo.checkout()
        self.view = fb.FilesView.open(self.root / "view.git", self.repo.url, self.ws)
        self.main = git(self.repo.bare, "rev-parse", "main")
        self.files = git(self.repo.bare, "rev-parse", fb.REF)

    def tearDown(self):
        self.tmp.cleanup()

    def unchanged(self):
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), self.main, "main was pushed")

    def test_a_staged_original_stops_the_save(self):
        write(self.ws / BILLS / "HB2" / "files" / "HB2.pdf", "%PDF")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 4, r.stdout + r.stderr)
        self.assertIn("they belong in refs/govbot/files", r.stdout)
        self.unchanged()

    def test_an_original_committed_on_main_stops_the_push(self):
        write(self.ws / BILLS / "HB2" / "files" / "HB2.pdf", "%PDF")
        git(self.ws, "add", "-A")
        git(self.ws, "commit", "-qm", "an original, committed by hand")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 4, r.stdout + r.stderr)
        self.assertIn("would be added to main", r.stdout)
        self.unchanged()

    def test_main_waits_for_files(self):
        d = self.view.materialize(f"{BILLS}/HB2", self.root / "scratch")
        write(d / "HB2.xml", "<bill/>")
        self.view.record(f"{BILLS}/HB2", d)
        self.view.commit("files: HB2\n")
        write(self.ws / BILLS / "HB2" / "substance.jsonl", "{}\n")
        hook = self.repo.bare / "hooks" / "pre-receive"
        write(hook, "#!/bin/sh\nwhile read old new ref; do [ \"$ref\" = refs/govbot/files ] && exit 1; done; exit 0\n")
        hook.chmod(0o755)
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("so main isn't either", r.stdout)
        self.unchanged()
        hook.unlink()
        r = save(self.ws, self.view.git_dir)  # the next save pushes both, files first
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"{BILLS}/HB2/files/HB2.xml", self.repo.tree(fb.REF))
        self.assertIn(f"{BILLS}/HB2/substance.jsonl", self.repo.tree("main"))

    def test_no_view_means_nothing_on_files_and_main_still_saves(self):
        md = self.ws / BILLS / "HB2" / "metadata.json"
        write(md, md.read_text().replace("A made-up bill HB2", "A made-up bill HB2, retitled"))
        r = save(self.ws, self.root / "no-view.git")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("nothing for refs/govbot/files to push", r.stdout)
        self.assertIn(b"retitled", self.repo.show("main", f"{BILLS}/HB2/metadata.json"))
        self.assertEqual(git(self.repo.bare, "rev-parse", fb.REF), self.files)

    def scraper_writes(self, files):
        """Another clone (the scraper) pushes to main meanwhile."""
        other = self.repo.checkout("scraper")
        for path, text in files.items():
            write(other / path, text)
        git(other, "add", "-A")
        git(other, "commit", "-qm", "scraper")
        git(other, "push", "-q", "origin", "main")

    def test_conflicts_keep_the_scrapers_data_our_time_and_our_substance(self):
        md = f"{BILLS}/HB1/metadata.json"
        theirs = json.loads((self.ws / md).read_text())
        theirs["title"] = "A retitled bill"
        theirs["_processing"] = {"logs_latest_update": "2027-02-01T00:00:00Z"}
        self.scraper_writes({md: json.dumps(theirs, indent=1), f"{BILLS}/HB1/substance.jsonl": '{"theirs": 1}\n',
                             "README.md": "# Florida: 2027 Regular Session\n\nMore words.\n"})
        ours = json.loads((self.ws / md).read_text())
        ours["_processing"] = {"text_extraction_latest_update": "2027-02-02T00:00:00Z",
                               "text_extraction_from_logs_update": "2027-01-20T00:00:00Z",
                               "text_extraction_from_content_update": "2027-01-25T00:00:00Z",
                               "substance_rebuild": "fl:t1"}
        write(self.ws / md, json.dumps(ours, indent=2))
        write(self.ws / BILLS / "HB1" / "substance.jsonl", '{"ours": 1}\n')
        self.assertEqual(git(self.ws, "rev-parse", "--is-shallow-repository"), "true")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = json.loads(self.repo.show("main", md))
        self.assertEqual(got["title"], "A retitled bill")
        self.assertEqual(got["_processing"], {"logs_latest_update": "2027-02-01T00:00:00Z",
                                              "text_extraction_latest_update": "2027-02-02T00:00:00Z",
                                              "text_extraction_from_logs_update": "2027-01-20T00:00:00Z",
                                              "text_extraction_from_content_update": "2027-01-25T00:00:00Z",
                                              "substance_rebuild": "fl:t1"})
        self.assertEqual(self.repo.show("main", f"{BILLS}/HB1/substance.jsonl"), b'{"ours": 1}\n')
        self.assertIn(b"More words.", self.repo.show("main", "README.md"))
        self.assertEqual(git(self.ws, "rev-parse", "--is-shallow-repository"), "false")  # main's history fetched
        self.assertEqual(git(self.repo.bare, "rev-parse", fb.REF), self.files)  # nothing of ours on files

    def metadata_conflict(self):
        """The scraper retitles HB1 on main; extract stamps it here. Returns HB1's metadata path."""
        md = f"{BILLS}/HB1/metadata.json"
        theirs = json.loads((self.ws / md).read_text())
        theirs["title"] = "A retitled bill"
        self.scraper_writes({md: json.dumps(theirs, indent=1)})
        ours = json.loads((self.ws / md).read_text())
        ours["_processing"] = {"text_extraction_latest_update": "2027-02-02T00:00:00Z"}
        write(self.ws / md, json.dumps(ours, indent=2))
        return md

    def test_a_merge_a_killed_save_left_open_is_aborted_by_the_next_save(self):
        md = self.metadata_conflict()
        git(self.ws, "commit", "-qam", "Extract text (a checkpoint's save, killed while merging)")
        git(self.ws, "fetch", "-q", "--unshallow", "origin", "+refs/heads/main:refs/remotes/origin/main")
        mark = self.ws / ".git" / "govbot-save-merge"
        write(mark, git(self.ws, "rev-parse", "origin/main") + "\n")
        git(self.ws, "merge", "-m", "other", "origin/main", check=False)  # marked, but not save.sh's merge
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertIn("A merge is already open", r.stdout)
        git(self.ws, "merge", "--abort")
        git(self.ws, "merge", "-m", SAVE_MERGE, "origin/main", check=False)  # save.sh's, left open
        self.assertEqual(subprocess.run(["git", "rev-parse", "-q", "--verify", "MERGE_HEAD"], cwd=self.ws,
                                        stdout=subprocess.DEVNULL).returncode, 0)
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("An earlier save's merge was left open", r.stdout)
        got = json.loads(self.repo.show("main", md))
        self.assertEqual((got["title"], got["_processing"]["text_extraction_latest_update"]),
                         ("A retitled bill", "2027-02-02T00:00:00Z"))
        self.assertFalse(mark.exists())

    def test_a_save_cancelled_while_merging_leaves_no_merge_open(self):
        # the runner's SIGTERM, under the bash the machine has (3.2 on macOS ran no EXIT trap on it before)
        self.metadata_conflict()
        bin_dir, flag = self.root / "slow-bin", self.root / "resolving"
        jq = subprocess.run(["which", "jq"], capture_output=True, text=True).stdout.strip()
        write(bin_dir / "jq", f"#!/bin/sh\ntouch '{flag}'\nsleep 2\nexec '{jq}' \"$@\"\n")
        (bin_dir / "jq").chmod(0o755)
        p = subprocess.Popen(["bash", str(SAVE), "--state", ST, "--view", str(self.view.git_dir)], cwd=self.ws,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                             env={**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}"})
        deadline = time.time() + 60
        while not flag.exists() and time.time() < deadline:
            time.sleep(0.1)
        self.assertTrue(flag.exists(), "never got to the conflict")
        p.send_signal(signal.SIGTERM)
        out, _ = p.communicate(timeout=60)
        self.assertEqual(p.returncode, 143, out)
        self.assertNotEqual(subprocess.run(["git", "rev-parse", "-q", "--verify", "MERGE_HEAD"], cwd=self.ws).returncode, 0)
        self.assertFalse((self.ws / ".git" / "govbot-save-merge").exists())
        self.unchanged_but_for_the_scraper()

    def test_an_unavailable_mark_extract_cleared_stays_cleared(self):
        md = f"{BILLS}/HB1/metadata.json"
        theirs = json.loads((self.ws / md).read_text())
        theirs["title"] = "A retitled bill"
        theirs["_processing"] = {"logs_latest_update": "2027-02-01T00:00:00Z",
                                 "text_extraction_latest_update": "2027-01-01T00:00:00Z",
                                 "text_extraction_unavailable": {"reason": "dead link", "checked_at": "2027-01-01"}}
        self.scraper_writes({md: json.dumps(theirs, indent=1)})
        ours = json.loads((self.ws / md).read_text())
        ours["_processing"] = {"text_extraction_latest_update": "2027-02-02T00:00:00Z",
                               "text_extraction_from_logs_update": ""}  # extracted; the mark cleared
        write(self.ws / md, json.dumps(ours, indent=2))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = json.loads(self.repo.show("main", md))
        self.assertEqual(got["title"], "A retitled bill")
        self.assertEqual(got["_processing"], {"logs_latest_update": "2027-02-01T00:00:00Z",
                                              "text_extraction_latest_update": "2027-02-02T00:00:00Z",
                                              "text_extraction_from_logs_update": ""})

    def test_the_save_lists_every_current_mark_and_removes_the_list_when_none_is_left(self):
        # extract's own early exits can't skip the list: the save rebuilds it from the marks it commits
        md = self.ws / BILLS / "HB2" / "metadata.json"
        data = json.loads(md.read_text())
        data["_processing"] = {"text_extraction_unavailable": {"reason": "dead_link", "checked_at": "2027-01-05T00:00:00Z"}}
        write(md, json.dumps(data, indent=2))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("📝 .extraction_unavailable.json: 1 bills still marked unavailable", r.stdout)
        self.assertEqual([e["metadata_file"] for e in json.loads(self.repo.show("main", ".extraction_unavailable.json"))],
                         [f"{BILLS}/HB2/metadata.json"])
        data["_processing"]["text_extraction_latest_update"] = "2027-01-06T00:00:00Z"  # text came later: stale
        write(md, json.dumps(data, indent=2))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("0 bills still marked unavailable (file removed)", r.stdout)
        self.assertNotIn(".extraction_unavailable.json", self.repo.tree("main"))

    def mark(self, where, bill, checked_at):
        md = where / BILLS / bill / "metadata.json"
        data = json.loads(md.read_text())
        data["_processing"] = {"text_extraction_unavailable": {"reason": "dead_link", "checked_at": checked_at}}
        return {f"{BILLS}/{bill}/metadata.json": json.dumps(data, indent=2)}

    def pushed_list(self):
        return [e["bill_id"] for e in json.loads(self.repo.show("main", ".extraction_unavailable.json"))]

    def test_the_list_follows_a_mark_the_merge_with_main_brings(self):
        # main moved on the server with a mark of its own (another run's), in a file this run didn't touch
        self.scraper_writes(self.mark(self.repo.checkout("other"), "HB1", "2027-01-04T00:00:00Z"))
        for path, text in self.mark(self.ws, "HB2", "2027-01-05T00:00:00Z").items():
            write(self.ws / path, text)
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.pushed_list(), ["HB1", "HB2"])
        self.assertIn("Extract: rebuild .extraction_unavailable.json after merging main",
                      git(self.repo.bare, "log", "-1", "--format=%s", "main"))

    @staticmethod
    def too_big_line(b, sha, seen, kept=None):
        return json.dumps({"bill": f"{BILLS}/{b}", "version": "Introduced", "url": f"https://example.org/{b}.pdf",
                           "path": f"{BILLS}/{b}/files/{b}.pdf", "media_type": "application/pdf", "bytes": 99614721,
                           "sha256": sha * 64, "limit_bytes": 99614720, "text_kept": True, "found_by": "extract",
                           "seen_at": seen, "asset": f"{sha * 16}-{b}.pdf", "kept_at": kept,
                           "kept_sha256_verified": kept is not None}) + "\n"

    def test_a_conflict_on_the_too_big_list_keeps_both_sides_lines(self):
        # another run listed HB1's file and, later, kept HB2's copy; this run listed HB2's (no copy) and HB3's
        kept = "https://github.com/o/r/releases/download/govbot-originals-too-big/x"
        theirs = (self.too_big_line("HB2", "b", "2027-01-02T00:00:00Z") + self.too_big_line("HB1", "a", "2027-01-03T00:00:00Z")
                  + self.too_big_line("HB2", "b", "2027-01-04T00:00:00Z", kept))
        self.scraper_writes({".windycivi/originals_too_big.jsonl": theirs})
        write(self.ws / ".windycivi" / "originals_too_big.jsonl",
              self.too_big_line("HB2", "b", "2027-01-02T00:00:00Z") + self.too_big_line("HB3", "c", "2027-01-05T00:00:00Z"))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("kept both sides' lines of .windycivi/originals_too_big.jsonl", r.stdout)
        got = [json.loads(x) for x in self.repo.show("main", ".windycivi/originals_too_big.jsonl").splitlines()]
        self.assertEqual([(e["bill"].rsplit("/", 1)[1], e["kept_at"]) for e in got],
                         [("HB1", None), ("HB2", kept), ("HB3", None)])  # one line each, HB2's with its copy

    def test_a_bad_line_on_either_side_of_the_too_big_list_doesnt_stop_the_save(self):
        # review S2: the server's side has a conflict marker and a cut line; the save goes through, the marker goes,
        # the cut line stays as it is (extract and the builder say it needs fixing)
        self.scraper_writes({".windycivi/originals_too_big.jsonl":
                             "<<<<<<< HEAD\n||||||| base\n" + self.too_big_line("HB1", "a", "2027-01-03T00:00:00Z")
                             + '{"bill": "cut'})  # diff3's base marker too (review D4)
        write(self.ws / ".windycivi" / "originals_too_big.jsonl", self.too_big_line("HB3", "c", "2027-01-05T00:00:00Z"))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = self.repo.show("main", ".windycivi/originals_too_big.jsonl").decode().splitlines()
        self.assertEqual([json.loads(x)["bill"].rsplit("/", 1)[1] for x in got[:2]], ["HB1", "HB3"])
        self.assertEqual(got[2:], ['{"bill": "cut'])

    def test_a_conflict_on_the_errors_file_keeps_both_sides_but_not_one_cleared(self):
        path = ".windycivi/errors/originals_not_kept.json"
        e = lambda tries: {"bill": "b", "tries": tries}
        base = {"HB1": e(1), "HB2": e(1)}
        other = self.repo.checkout("other")
        write(other / path, json.dumps(base))
        git(other, "add", "-A"); git(other, "commit", "-qm", "errors"); git(other, "push", "-q", "origin", "main")
        git(self.ws, "pull", "-q", "--no-rebase", "origin", "main")
        self.main = None
        # the server: HB1 kept since (cleared), HB3 new; here: HB2 tried again, HB4 new
        self.scraper_writes({path: json.dumps({"HB2": e(1), "HB3": e(1)})})
        write(self.ws / path, json.dumps({"HB1": e(1), "HB2": e(2), "HB4": e(1)}))
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("merged both sides' entries of", r.stdout)
        got = json.loads(self.repo.show("main", path))
        self.assertEqual({k: v["tries"] for k, v in got.items()}, {"HB2": 2, "HB3": 1, "HB4": 1})

    def test_a_conflict_on_the_list_itself_is_resolved_by_rebuilding_it(self):
        other = self.repo.checkout("other")
        theirs = self.mark(other, "HB1", "2027-01-04T00:00:00Z")
        theirs[".extraction_unavailable.json"] = json.dumps([{"bill_id": "HB1", "note": "their list"}]) + "\n"
        self.scraper_writes(theirs)
        for path, text in self.mark(self.ws, "HB2", "2027-01-05T00:00:00Z").items():
            write(self.ws / path, text)
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("main changed on the server with conflicts", r.stdout)
        self.assertEqual(self.pushed_list(), ["HB1", "HB2"])
        self.assertNotIn(b"their list", self.repo.show("main", ".extraction_unavailable.json"))

    def test_a_conflict_on_the_list_with_a_failed_rebuild_still_commits_a_list_that_parses(self):
        other = self.repo.checkout("other")
        theirs = self.mark(other, "HB1", "2027-01-04T00:00:00Z")
        theirs[".extraction_unavailable.json"] = json.dumps([{"bill_id": "HB1", "note": "their list"}]) + "\n"
        self.scraper_writes(theirs)
        for path, text in self.mark(self.ws, "HB2", "2027-01-05T00:00:00Z").items():
            write(self.ws / path, text)
        ours = [{"bill_id": "HB2", "note": "our list"}]  # as an earlier checkpoint of this run wrote it
        write(self.ws / ".extraction_unavailable.json", json.dumps(ours) + "\n")
        # a python3 whose list rebuild fails (killed, a full disk); everything else runs as usual
        real = shutil.which("python3")
        fake = self.root / "bin" / "python3"
        write(fake, f'#!/bin/sh\ncase "$1" in *unavailable_list.py) exit 1 ;; esac\nexec "{real}" "$@"\n')
        fake.chmod(0o755)
        r = save(self.ws, self.view.git_dir, PATH=f"{fake.parent}{os.pathsep}{os.environ['PATH']}")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("main changed on the server with conflicts", r.stdout)
        self.assertIn("::warning::couldn't rebuild .extraction_unavailable.json", r.stdout)
        listed = json.loads(self.repo.show("main", ".extraction_unavailable.json"))  # parses: no conflict markers
        self.assertIn(listed, ([{"bill_id": "HB1", "note": "their list"}], ours))  # one side: stale but valid

    def assert_the_save_stops_on_a_failed_jq(self, server_file, message, our_file=None):
        """The scraper writes server_file as HB1's metadata.json while this run stamps HB1 (our_file, if given, is
        what this run committed instead). Two saves (a checkpoint's, then the last step's) each stop, push nothing
        and leave nothing to stage."""
        md = f"{BILLS}/HB1/metadata.json"
        self.scraper_writes({md: server_file})
        main = git(self.repo.bare, "rev-parse", "main")
        ours = json.loads((self.ws / md).read_text())
        ours["_processing"] = {"text_extraction_latest_update": "2027-02-02T00:00:00Z"}
        write(self.ws / md, json.dumps(ours, indent=2) if our_file is None else our_file)
        write(self.ws / BILLS / "HB1" / "substance.jsonl", '{"ours": 1}\n')
        for attempt in (1, 2):
            r = save(self.ws, self.view.git_dir)
            self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
            self.assertIn(f"{message} {md}: jq failed", r.stdout)
            self.assertIn("::error::main can't be merged", r.stdout)
            self.assertNotIn("kept extract's stamp", r.stdout)
            self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)  # nothing pushed
            self.assertNotEqual(subprocess.run(["git", "rev-parse", "-q", "--verify", "MERGE_HEAD"],
                                               cwd=self.ws).returncode, 0)
            self.assertEqual(git(self.ws, "status", "--porcelain", "--untracked-files=all"), "")
            self.assertNotIn(".tmp", git(self.ws, "ls-files"))
            self.assertFalse((self.ws / ".git" / "govbot-save-metadata.json").exists())
        return md, ours

    def test_a_stamp_that_cant_be_put_back_stops_the_save_and_leaves_nothing_to_stage(self):
        # the server's metadata.json doesn't parse, so jq can't put extract's stamp back in it: the save used to
        # go on, log the stamp as kept, push main without it, and leave metadata.json.tmp for the next save
        md, ours = self.assert_the_save_stops_on_a_failed_jq('{"title": "A retitled bill",\n',
                                                              "couldn't put extract's stamp back in")
        self.assertEqual(json.loads(git(self.ws, "show", f"HEAD:{md}"))["_processing"], ours["_processing"])

    def test_an_empty_server_file_stops_the_save_too(self):
        # jq prints nothing for an empty file and, without -e, exits 0: an empty metadata.json would be pushed
        md, ours = self.assert_the_save_stops_on_a_failed_jq("", "couldn't put extract's stamp back in")
        self.assertEqual(json.loads(git(self.ws, "show", f"HEAD:{md}"))["_processing"], ours["_processing"])

    def test_a_stamp_that_cant_be_read_from_our_side_stops_the_save_with_an_error(self):
        self.assert_the_save_stops_on_a_failed_jq('{"title": "A retitled bill"}\n',
                                                  "couldn't read extract's stamp from our", our_file="")

    def test_a_bill_deleted_on_main_stays_deleted(self):
        # a modify/delete conflict used to leave the merge open, and the next save brought
        # the bill back
        other = self.repo.checkout("scraper")
        git(other, "rm", "-rq", f"{BILLS}/HB1")
        git(other, "commit", "-qm", "HB1 removed")
        git(other, "push", "-q", "origin", "main")
        main = git(self.repo.bare, "rev-parse", "main")
        md = self.ws / BILLS / "HB1" / "metadata.json"
        write(md, md.read_text().replace('"HB1"', '"HB1", "_processing": {"text_extraction_latest_update": "x"}', 1))
        write(self.ws / BILLS / "HB1" / "substance.jsonl", "{}\n")
        for attempt in (1, 2):  # the checkpoint's save, then the last step's
            r = save(self.ws, self.view.git_dir)
            self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
            self.assertIn("deleted on one side", r.stdout)
            self.assertIn("Every save of main in this run stops here", r.stdout)
            self.assertNotEqual(subprocess.run(["git", "rev-parse", "-q", "--verify", "MERGE_HEAD"], cwd=self.ws).returncode, 0)
            self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)
        self.assertNotIn(f"{BILLS}/HB1/metadata.json", self.repo.tree("main"))

    def test_an_open_merge_is_never_committed(self):
        self.scraper_writes({"README.md": "# theirs\n"})
        write(self.ws / "README.md", "# ours\n")
        git(self.ws, "commit", "-qam", "ours")
        git(self.ws, "fetch", "-q", "--unshallow", "origin", "main")
        git(self.ws, "merge", "origin/main", check=False)  # left open by someone
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertIn("A merge is already open", r.stdout)
        self.unchanged_but_for_the_scraper()

    def unchanged_but_for_the_scraper(self):
        self.assertEqual(git(self.repo.bare, "log", "-1", "--format=%s", "main"), "scraper")

    def test_main_rewritten_on_the_server_is_its_own_error(self):
        fresh = self.root / "rewritten"
        git(self.root, "init", "-q", "-b", "main", str(fresh))
        write(fresh / "README.md", "# rebuilt\n")
        git(fresh, "add", "-A")
        git(fresh, "commit", "-qm", "rebuilt")
        git(fresh, "push", "-q", "--force", str(self.repo.bare), "main")
        write(self.ws / BILLS / "HB2" / "substance.jsonl", "{}\n")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertIn("don't merge, though nothing conflicts", r.stdout)
        self.assertNotIn("with conflicts; resolving", r.stdout)
        self.assertEqual(git(self.repo.bare, "log", "-1", "--format=%s", "main"), "rebuilt")

    def test_a_conflict_it_doesnt_know_stops_without_pushing(self):
        self.scraper_writes({"README.md": "# Florida: theirs\n"})
        write(self.ws / "README.md", "# Florida: ours\n")
        git(self.ws, "add", "-A")
        git(self.ws, "commit", "-qm", "ours")
        main = git(self.repo.bare, "rev-parse", "main")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 5, r.stdout + r.stderr)
        self.assertIn("README.md", r.stdout)
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)
        self.assertEqual(git(self.ws, "status", "--porcelain"), "")  # the merge was aborted, nothing half-done


@unittest.skipUnless(os.environ.get("SUBSTANCE_PYTHON") or __import__("importlib").util.find_spec("jsonschema"),
                     "the substance builder needs jsonschema (or SUBSTANCE_PYTHON naming a Python with it)")
class EndToEnd(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.site = Site()
        self.repo = Repo(self.root, self.site.url)
        self.ws = self.repo.checkout()

    def tearDown(self):
        self.site.close()
        self.tmp.cleanup()

    def extract(self, **env):
        r = subprocess.run([sys.executable, str(HERE / "main.py"), "--state", ST, "--data-folder", str(self.ws),
                            "--incremental", "--files-view", str(self.root / "view.git"), "--scratch",
                            str(self.root / "scratch"), "--made-by", MADE_BY, "--save-script", str(SAVE)],
                           capture_output=True, text=True, env={**os.environ, **env})
        out = r.stdout + r.stderr
        r2 = save(self.ws, self.root / "view.git")  # the action's last step
        return r.returncode, out, r2

    def test_originals_go_to_files_and_substance_to_main(self):
        files_before = self.repo.tree(fb.REF)
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", EXTRACT_CHECKPOINT_SECONDS="0")
        self.assertEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("main pushed", out)  # saved at the checkpoints, not only at the end
        self.assertEqual(sorted(self.site.asked), ["/HB1.xml", "/HB2.xml"])  # the filed version wasn't asked for

        files = self.repo.tree(fb.REF)
        self.assertEqual({p: o for p, o in files.items() if p in files_before}, files_before)  # nothing changed
        for b in ("HB1", "HB2"):
            name = create_safe_filename(f"{self.site.url}/{b}.xml", "Introduced", "xml")
            self.assertIn(f"{BILLS}/{b}/files/{name}", files)
            self.assertIn(f"{BILLS}/{b}/files/{name.replace('.xml', '_extracted.txt')}", files)

        # main: no original in any commit, ever; each bill's substance.jsonl and extraction time
        ever = git(self.repo.bare, "log", "--format=", "--name-only", "main").splitlines()
        self.assertFalse([p for p in ever if "/files/" in p])
        for b in ("HB1", "HB2"):
            md = json.loads(self.repo.show("main", f"{BILLS}/{b}/metadata.json"))
            self.assertIn("text_extraction_latest_update", md["_processing"])
            lines = [json.loads(x) for x in self.repo.show("main", f"{BILLS}/{b}/substance.jsonl").decode().splitlines()]
            self.assertEqual({l["made_by"] for l in lines}, {MADE_BY})
            held = [l["original"] for l in lines if l["original"]]
            self.assertEqual(len(held), 2 if b == "HB1" else 1)
            for o in held:  # every original a line names is on the pushed files branch, same bytes
                self.assertEqual(o["branch"], "files")
                self.assertEqual(hashlib.sha256(self.repo.show(fb.REF, o["path"])).hexdigest(), o["sha256"])
            texts = [l for l in lines if l["status"] == "have" and l["how"] == "extracted"]
            self.assertEqual(len(texts), 2 if b == "HB1" else 1)

        # the next run: nothing to do, nothing asked for, nothing pushed
        main, files_tip = git(self.repo.bare, "rev-parse", "main"), git(self.repo.bare, "rev-parse", fb.REF)
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("Already extracted - skipping", out)
        self.assertEqual(len(self.site.asked), 2)
        self.assertEqual((git(self.repo.bare, "rev-parse", "main"), git(self.repo.bare, "rev-parse", fb.REF)),
                         (main, files_tip))
        self.assertFalse(list((self.root / "scratch").rglob("*.*")), "scratch copies left behind")

    def test_originals_over_the_limit_arent_kept_and_are_listed_on_main(self):
        # a tiny limit stands in for 95 MiB: every version the site serves is over it; HB1's filed version on
        # files (over it too) stays as it is
        files_before = self.repo.tree(fb.REF)
        rc, out, last = self.extract(EXTRACT_MAX_ORIGINAL_BYTES="150", GOVBOT_RELEASE_TOKEN="")
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertEqual(sorted(self.site.asked), ["/HB1.xml", "/HB2.xml"])
        self.assertEqual(self.repo.tree(fb.REF), files_before)  # nothing added, nothing deleted
        listed = [json.loads(x) for x in self.repo.show("main", ".windycivi/originals_too_big.jsonl").splitlines()]
        self.assertEqual(sorted((e["bill"], e["url"], e["text_kept"]) for e in listed),
                         [(f"{BILLS}/{b}", f"{self.site.url}/{b}.xml", False) for b in ("HB1", "HB2")])
        self.assertEqual({e["bytes"] for e in listed}, {len(xml(f"{b} as introduced")) for b in ("HB1", "HB2")})
        for b in ("HB1", "HB2"):
            lines = [json.loads(x) for x in self.repo.show("main", f"{BILLS}/{b}/substance.jsonl").decode().splitlines()]
            [intro] = [l for l in lines if l["version"] == "Introduced" and l["source"] == "state_text"]
            self.assertEqual(intro["status"], "tried_failed")
            self.assertEqual(intro["caveats"][0]["code"], "too_big")
            self.assertIn("this one's copy isn't kept yet", intro["caveats"][0]["says"])
            self.assertIn("see .windycivi/originals_too_big.jsonl", intro["caveats"][0]["says"])
        filed = [json.loads(x) for x in self.repo.show("main", f"{BILLS}/HB1/substance.jsonl").decode().splitlines()]
        self.assertEqual([l["status"] for l in filed if l["version"] == "Filed" and l["source"] == "state_text"], ["have"])
        # no copy could be kept (no token here: GitHub's releases are faked in test_too_big): said, and recorded
        # as not configured, not as a failed try
        self.assertIn("::error::An original too big for git has no copy kept", out)
        errors = json.loads(self.repo.show("main", ".windycivi/errors/originals_not_kept.json"))
        self.assertEqual(sorted((e["url"], e["tries"], e["not_configured"]) for e in errors.values()),
                         [(f"{self.site.url}/{b}.xml", 0, True) for b in ("HB1", "HB2")])
        # so the next run takes both bills again and downloads them again; still no try counted; the list as it was
        rc, out, last = self.extract(EXTRACT_MAX_ORIGINAL_BYTES="150", GOVBOT_RELEASE_TOKEN="")
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("original(s) too big for git with no copy kept yet - processing", out)
        self.assertEqual(sorted(self.site.asked[2:]), ["/HB1.xml", "/HB2.xml"])
        errors = json.loads(self.repo.show("main", ".windycivi/errors/originals_not_kept.json"))
        self.assertEqual({e["tries"] for e in errors.values()}, {0})
        self.assertEqual(len(self.repo.show("main", ".windycivi/originals_too_big.jsonl").splitlines()), 2)
        self.assertEqual(self.repo.tree(fb.REF), files_before)

    def test_a_failing_builder_stops_extract_and_commits_nothing_of_its_bills(self):
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", SUBSTANCE_PYTHON=sys.executable + "-missing")
        self.assertNotEqual(rc, 0)
        self.assertIn("Extraction stopped", out)
        self.assertNotIn(f"{BILLS}/HB1/substance.jsonl", self.repo.tree("main"))
        self.assertEqual(len([p for p in self.repo.tree(fb.REF) if "/HB1/" in p]), 2)  # only the filed version
        for b in ("HB1", "HB2"):  # and no stamp: the next run handles them again
            md = json.loads(self.repo.show("main", f"{BILLS}/{b}/metadata.json"))
            self.assertNotIn("_processing", md)

    def push_from_ws(self, bill, change):
        md = self.ws / BILLS / bill / "metadata.json"
        if change == "updated":  # the scraper saw a newer log
            d = json.loads(md.read_text())
            d["_processing"]["logs_latest_update"] = "2999-01-01T00:00:00Z"
            write(md, json.dumps(d, indent=2) + "\n")
        else:
            (self.ws / BILLS / bill / "substance.jsonl").unlink()
        git(self.ws, "commit", "-qam", f"{bill} {change}")
        git(self.ws, "push", "-q", "origin", "main")

    def test_an_updated_bill_whose_build_fails_is_processed_next_run(self):
        # the rerun reads metadata.json, which must not say the update was handled
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.push_from_ws("HB2", "updated")
        before = json.loads(self.repo.show("main", f"{BILLS}/HB2/metadata.json"))["_processing"]
        rc, out, last = self.extract(SUBSTANCE_PYTHON=sys.executable + "-missing")
        self.assertNotEqual(rc, 0)
        self.assertIn("HB2: Bill updated since last extraction - processing", out)
        self.assertEqual(json.loads(self.repo.show("main", f"{BILLS}/HB2/metadata.json"))["_processing"], before)
        self.assertEqual(json.loads((self.ws / BILLS / "HB2" / "metadata.json").read_text())["_processing"], before)
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB2: Bill updated since last extraction - processing", out)
        self.assertNotIn("HB2: Already extracted", out)
        after = json.loads(self.repo.show("main", f"{BILLS}/HB2/metadata.json"))["_processing"]
        self.assertGreater(after["text_extraction_latest_update"], before["text_extraction_latest_update"])

    def test_a_stamped_bill_without_substance_is_processed_again(self):
        # substance.jsonl missing on main means the bill's extraction wasn't saved there
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.push_from_ws("HB1", "lost its substance.jsonl")
        asked = len(self.site.asked)
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB1: No substance.jsonl - processing", out)
        self.assertIn("HB2: Already extracted - skipping", out)
        self.assertIn(f"{BILLS}/HB1/substance.jsonl", self.repo.tree("main"))
        self.assertEqual(len(self.site.asked), asked)  # its originals were on `files`: nothing downloaded again

    def test_a_version_format_pushes_before_the_flush_is_extracted_next_run(self):
        # the stamp is written at the flush, up to 99 bills later; it must still say
        # when the bill was handled, or format's newer version looks already extracted
        pushed = {}
        def format_pushes(path):
            if len(self.site.asked) != 2 or pushed:
                return  # on the second bill's download: the first is handled, not flushed yet
            first = self.site.asked[0].strip("/").split(".")[0]
            fmt = self.repo.checkout("format")
            md = fmt / BILLS / first / "metadata.json"
            d = json.loads(md.read_text())
            d["versions"].append({"note": "Amended", "date": "2027-02-01",
                                  "links": [{"url": f"{self.site.url}/{first}-v2.xml", "media_type": "text/xml"}]})
            d.setdefault("_processing", {})["logs_latest_update"] = datetime.utcnow().isoformat() + "Z"
            write(md, json.dumps(d, indent=2) + "\n")
            git(fmt, "commit", "-qam", f"format: {first} amended")
            git(fmt, "push", "-q", "origin", "main")
            pushed[first] = d["_processing"]["logs_latest_update"]
            time.sleep(0.05)
        self.site.on_get = format_pushes
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="2", EXTRACT_CHECKPOINT_SECONDS="100000")
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        [(first, at)] = pushed.items()
        md = json.loads(self.repo.show("main", f"{BILLS}/{first}/metadata.json"))
        self.assertEqual(md["_processing"]["logs_latest_update"], at)  # format's version, merged
        self.assertLess(md["_processing"]["text_extraction_latest_update"], at)  # handled before it
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn(f"{first}: Bill updated since last extraction - processing", out)
        self.assertEqual(self.site.asked.count(f"/{first}-v2.xml"), 1)
        self.assertIn(f"{first}-v2", self.repo.show("main", f"{BILLS}/{first}/substance.jsonl").decode())

    def test_a_version_pushed_after_the_checkout_with_an_earlier_time_is_extracted_next_run(self):
        # the run's checkout (08:00) has HB1 due; format pushes a newer version scraped at 09:00; the run handles
        # HB1 at 10:00 from its checkout. The stamp (10:00) is later than the newer version's time, so the clock
        # rule called it extracted: the recorded version (08:00's) says it isn't.
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        now = lambda: (time.sleep(0.01), datetime.utcnow().isoformat() + "Z")[1]
        md = self.ws / BILLS / "HB1" / "metadata.json"
        d = json.loads(md.read_text())
        due = d["_processing"]["logs_latest_update"] = now()
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", "HB1 scraped again (the checkout)")
        git(self.ws, "push", "-q", "origin", "main")
        fmt = self.repo.checkout("format")
        md2 = fmt / BILLS / "HB1" / "metadata.json"
        d = json.loads(md2.read_text())
        d["versions"].append({"note": "Amended", "date": "2027-02-01",
                              "links": [{"url": f"{self.site.url}/HB1-v2.xml", "media_type": "text/xml"}]})
        newer = d["_processing"]["logs_latest_update"] = now()
        write(md2, json.dumps(d, indent=2) + "\n")
        git(fmt, "commit", "-qam", "format: HB1 amended")
        git(fmt, "push", "-q", "origin", "main")
        now()
        rc, out, last = self.extract()  # from the checkout: HB1 as it was at "08:00"
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB1: Bill updated since last extraction - processing", out)
        self.assertEqual(self.site.asked.count("/HB1-v2.xml"), 0)
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["logs_latest_update"], newer)  # format's version, merged
        self.assertGreater(got["text_extraction_latest_update"], newer)  # the clock rule would skip it
        self.assertEqual(got["text_extraction_from_logs_update"], due)  # the version extracted
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB1: Bill updated since last extraction - processing", out)
        self.assertIn("HB2: Already extracted - skipping", out)
        self.assertEqual(self.site.asked.count("/HB1-v2.xml"), 1)
        self.assertIn(b"HB1-v2", self.repo.show("main", f"{BILLS}/HB1/substance.jsonl"))
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["text_extraction_from_logs_update"], newer)
        rc, out, last = self.extract()  # and then it's done
        self.assertIn("HB1: Already extracted - skipping", out)

    def test_a_version_first_logged_after_an_extraction_is_extracted(self):
        # a version without logs_latest_update is recorded as "", so the first logged
        # version differs from it even when its time is earlier than the stamp
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["text_extraction_from_logs_update"], "")
        fmt = self.repo.checkout("format")
        md = fmt / BILLS / "HB1" / "metadata.json"
        d = json.loads(md.read_text())
        d["versions"].append({"note": "Amended", "date": "2027-02-01",
                              "links": [{"url": f"{self.site.url}/HB1-v2.xml", "media_type": "text/xml"}]})
        d["_processing"]["logs_latest_update"] = "2020-01-01T00:00:00Z"  # earlier than the stamp
        write(md, json.dumps(d, indent=2) + "\n")
        git(fmt, "commit", "-qam", "format: HB1 amended, first logged")
        git(fmt, "push", "-q", "origin", "main")
        git(self.ws, "pull", "-q", "--no-rebase", "origin", "main")
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB1: Bill updated since last extraction - processing", out)
        self.assertEqual(self.site.asked.count("/HB1-v2.xml"), 1)
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["text_extraction_from_logs_update"], "2020-01-01T00:00:00Z")

    def test_a_new_version_with_no_new_action_is_extracted(self):
        # a scraper fix adds a version and no action: format bumps content_latest_update only
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["text_extraction_from_content_update"], "")
        fmt = self.repo.checkout("format")
        md = fmt / BILLS / "HB1" / "metadata.json"
        d = json.loads(md.read_text())
        d["versions"].append({"note": "Amended", "date": "2027-02-01",
                              "links": [{"url": f"{self.site.url}/HB1-v2.xml", "media_type": "text/xml"}]})
        d["_processing"]["content_latest_update"] = "2027-02-01T10:00:00Z"
        write(md, json.dumps(d, indent=2) + "\n")
        git(fmt, "commit", "-qam", "format: HB1 gained a version, no new action")
        git(fmt, "push", "-q", "origin", "main")
        git(self.ws, "pull", "-q", "--no-rebase", "origin", "main")
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("HB1: Bill's data changed with no new action since last extraction - processing", out)
        self.assertIn("HB2: Already extracted - skipping", out)
        self.assertEqual(self.site.asked.count("/HB1-v2.xml"), 1)
        self.assertIn(b"HB1-v2", self.repo.show("main", f"{BILLS}/HB1/substance.jsonl"))
        got = json.loads(self.repo.show("main", f"{BILLS}/HB1/metadata.json"))["_processing"]
        self.assertEqual(got["text_extraction_from_content_update"], "2027-02-01T10:00:00Z")
        self.assertEqual(got["content_latest_update"], "2027-02-01T10:00:00Z")  # format's, untouched
        main = git(self.repo.bare, "rev-parse", "main")
        rc, out, last = self.extract()  # and then it's done: nothing rebuilt, nothing pushed
        self.assertIn("HB1: Already extracted - skipping", out)
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)

    def test_a_run_killed_during_a_flush_saves_no_stamp(self):
        # stamps reach main only with their bills' substance.jsonl
        hang = self.root / "hanging-builder"
        write(hang, "#!/bin/sh\nsleep 600\n")
        hang.chmod(0o755)
        view = self.root / "view.git"
        for how in (signal.SIGKILL, signal.SIGTERM):  # killed outright; cancelled (the runner's SIGTERM)
            p = subprocess.Popen([sys.executable, str(HERE / "main.py"), "--state", ST, "--data-folder", str(self.ws),
                                  "--incremental", "--files-view", str(view), "--scratch", str(self.root / "scratch"),
                                  "--made-by", MADE_BY, "--save-script", str(SAVE)], start_new_session=True,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                 env={**os.environ, "SUBSTANCE_PYTHON": str(hang), "EXTRACT_BUILD_EVERY": "2"})
            deadline = time.time() + 60
            while not (view / "extract-unbuilt.txt").exists() and time.time() < deadline:
                time.sleep(0.2)
            self.assertTrue((view / "extract-unbuilt.txt").exists(), "the flush never started")
            # The journal is written before the stamps, and each stamp rewrites metadata.json in place (empty for
            # a moment): wait until HB1's is on disk, whole, before killing the run mid-flush.
            md, stamped = self.ws / BILLS / "HB1" / "metadata.json", {}
            while time.time() < deadline:
                try:
                    stamped = json.loads(md.read_text()).get("_processing") or {}
                except ValueError:
                    stamped = {}
                if "text_extraction_latest_update" in stamped:
                    break
                time.sleep(0.05)
            self.assertIn("text_extraction_latest_update", stamped, "HB1's stamp never reached the disk mid-flush")
            if how == signal.SIGKILL:
                os.killpg(p.pid, how)
            else:
                p.send_signal(how)
            p.wait(timeout=60)
            if how == signal.SIGTERM:
                os.killpg(p.pid, signal.SIGKILL) if p.poll() is None else None
                self.assertFalse((view / "extract-unbuilt.txt").exists(), "SIGTERM: the flush undid itself")
            r = save(self.ws, view)  # the action's last step
            self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
            for b in ("HB1", "HB2"):
                self.assertNotIn("_processing", json.loads(self.repo.show("main", f"{BILLS}/{b}/metadata.json")), how)
                self.assertNotIn(f"{BILLS}/{b}/substance.jsonl", self.repo.tree("main"))
        rc, out, last = self.extract()  # the next run handles both bills again
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertNotIn("Already extracted", out)
        self.assertEqual(out.count("No extraction timestamp - processing"), 2, out)
        for b in ("HB1", "HB2"):
            self.assertIn("text_extraction_latest_update", json.loads(self.repo.show("main", f"{BILLS}/{b}/metadata.json"))["_processing"])
            self.assertIn(f"{BILLS}/{b}/substance.jsonl", self.repo.tree("main"))

    # Trigger 2: a rebuild token in states.json (utils/two_branch.py)

    def tokens(self, **by_state):
        """A states.json with these rebuild tokens ('_all' for every state's); extract reads it, the builder doesn't."""
        s = {st: {"rebuild": v} for st, v in by_state.items() if st != "_all"}
        if "_all" in by_state:
            s["_rebuild"] = by_state["_all"]
        path = self.root / "tokens.json"
        write(path, json.dumps(s))
        return {"EXTRACT_STATES_JSON": str(path)}

    def processing(self, b):
        return json.loads(self.repo.show("main", f"{BILLS}/{b}/metadata.json"))["_processing"]

    def ok(self, got):
        rc, out, last = got
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        return out

    def test_a_changed_rebuild_token_rebuilds_every_bill_once_downloading_nothing(self):
        self.ok(self.extract(**self.tokens()))
        stamps = {b: self.processing(b) for b in ("HB1", "HB2")}
        self.assertFalse([b for b in stamps if "substance_rebuild" in stamps[b]])  # no token set: none recorded
        asked, files_tip = len(self.site.asked), git(self.repo.bare, "rev-parse", fb.REF)
        out = self.ok(self.extract(**self.tokens(fl="2027-02-01-fl-settings")))
        for b in ("HB1", "HB2"):
            self.assertIn(f"{b}: substance settings changed (fl:2027-02-01-fl-settings) - rebuilding its substance only", out)
            got = self.processing(b)
            self.assertEqual(got.pop("substance_rebuild"), "fl:2027-02-01-fl-settings")
            self.assertEqual(got, stamps[b])  # its extraction stamps as they were
        self.assertEqual(len(self.site.asked), asked)  # nothing downloaded
        self.assertEqual(git(self.repo.bare, "rev-parse", fb.REF), files_tip)  # no original added or changed
        self.assertIn("Rebuilt for new settings (substance only, nothing downloaded): 2", out)
        # the same token, or another state's changed: nothing rebuilt, nothing pushed
        main = git(self.repo.bare, "rev-parse", "main")
        for env in (self.tokens(fl="2027-02-01-fl-settings"), self.tokens(fl="2027-02-01-fl-settings", nj="x")):
            out = self.ok(self.extract(**env))
            self.assertEqual(out.count("Already extracted - skipping"), 2, out)
            self.assertNotIn("rebuilding", out)
            self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)
        # every state's token (a builder fix): rebuilt once more, both tokens recorded
        out = self.ok(self.extract(**self.tokens(fl="2027-02-01-fl-settings", _all="2027-03-01-builder")))
        self.assertEqual(out.count("rebuilding its substance only"), 2, out)
        self.assertEqual(self.processing("HB1")["substance_rebuild"], "all:2027-03-01-builder fl:2027-02-01-fl-settings")
        self.assertEqual(len(self.site.asked), asked)

    def test_a_token_for_some_sessions_rebuilds_those_only(self):
        self.ok(self.extract(**self.tokens()))
        out = self.ok(self.extract(**self.tokens(fl="t1")))
        self.assertEqual(out.count("rebuilding its substance only"), 2, out)
        main = git(self.repo.bare, "rev-parse", "main")
        # another session's token, "*" kept as the string it was: nothing rebuilt here
        out = self.ok(self.extract(**self.tokens(fl={"*": "t1", "2025": "t2"})))
        self.assertNotIn("rebuilding", out)
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)
        # this session's: rebuilt once, recorded with the session
        env = self.tokens(fl={"*": "t1", "2025": "t2", SESS: "t2"})
        out = self.ok(self.extract(**env))
        self.assertIn(f"HB1: substance settings changed (fl/{SESS}:t2) - rebuilding its substance only", out)
        self.assertEqual({self.processing(b)["substance_rebuild"] for b in ("HB1", "HB2")}, {f"fl/{SESS}:t2"})
        out = self.ok(self.extract(**env))
        self.assertEqual(out.count("Already extracted - skipping"), 2, out)
        self.assertNotIn("rebuilding", out)

    def test_a_bill_extracted_for_another_reason_records_the_token_and_isnt_rebuilt_again(self):
        self.ok(self.extract(**self.tokens()))
        self.push_from_ws("HB2", "updated")
        env = self.tokens(fl="t1")
        out = self.ok(self.extract(**env))
        self.assertIn("HB2: Bill updated since last extraction - processing", out)
        self.assertIn("HB1: substance settings changed (fl:t1) - rebuilding its substance only", out)
        self.assertEqual({self.processing(b)["substance_rebuild"] for b in ("HB1", "HB2")}, {"fl:t1"})
        out = self.ok(self.extract(**env))
        self.assertEqual(out.count("Already extracted - skipping"), 2, out)

    def builder(self, name, script):
        """A stand-in substance builder: `script` (sh), then the real one with the same arguments."""
        path = self.root / name
        real_python = os.environ.get("SUBSTANCE_PYTHON") or sys.executable  # outside the f-string: Python 3.11 can't nest these quotes
        write(path, f'#!/bin/sh\n{script}\nexec "{real_python}" "$@"\n')
        path.chmod(0o755)
        return str(path)

    def test_a_rebuild_stopped_part_way_resumes_with_the_bills_left(self):
        self.ok(self.extract(**self.tokens()))
        count = self.root / "builds"
        # the second build stops extract as the 355-minute cap does (SIGTERM)
        stops = self.builder("builder-stops-second", f'echo x >> "{count}"\n[ "$(wc -l < "{count}")" -eq 2 ] && {{ kill -TERM $PPID; exit 1; }}')
        env = self.tokens(fl="t1")
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", SUBSTANCE_PYTHON=stops, **env)
        self.assertNotEqual(rc, 0, out)  # stopped on the second bill
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        done = {b: self.processing(b).get("substance_rebuild") for b in ("HB1", "HB2")}
        self.assertEqual(sorted(done.values(), key=str), [None, "fl:t1"], done)
        left = next(b for b, v in done.items() if v is None)
        out = self.ok(self.extract(**env))
        self.assertEqual(out.count("rebuilding its substance only"), 1, out)  # only the bill left
        self.assertIn(f"{left}: substance settings changed", out)
        self.assertEqual({self.processing(b)["substance_rebuild"] for b in ("HB1", "HB2")}, {"fl:t1"})

    def fails_on(self, bill):
        """A stand-in builder that fails on any batch with `bill` in it."""
        return self.builder(f"builder-fails-{bill}", 'prev=""\nfor a; do [ "$prev" = --bills ] && grep -qx "%s" "$a" && exit 1; prev=$a; done' % bill)

    def test_a_rebuild_the_builder_fails_on_is_left_out_and_not_tried_again_for_its_token(self):
        # review of #645, 3: one old bill failing the builder stopped extract and failed the same way every night
        self.ok(self.extract(**self.tokens()))
        hb2_before = self.repo.show("main", f"{BILLS}/HB2/substance.jsonl")
        fails = self.fails_on("HB2")
        rc, out, last = self.extract(SUBSTANCE_PYTHON=fails, **self.tokens(fl="t1"))
        self.assertNotEqual(rc, 0, out)  # an error tonight, and it says which bill
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("building them one at a time", out)
        self.assertIn("HB2: its rebuild failed", out)
        self.assertIn("HB2 (rebuild)", out)
        self.assertEqual(self.processing("HB1")["substance_rebuild"], "fl:t1")  # the rest of its batch is rebuilt
        hb2 = self.processing("HB2")
        self.assertNotIn("substance_rebuild", hb2)
        self.assertEqual(hb2["substance_rebuild_failed"], "fl:t1")
        self.assertEqual(self.repo.show("main", f"{BILLS}/HB2/substance.jsonl"), hb2_before)  # its old substance stays
        # the next night, the same token: not tried again, said, and not an error
        out = self.ok(self.extract(SUBSTANCE_PYTHON=fails, **self.tokens(fl="t1")))
        self.assertNotIn("rebuilding", out)
        self.assertIn("Rebuild failed on an earlier run (old substance kept, not tried again for this token): 1 (HB2)", out)
        # a new token tries it again; once built, the mark goes
        out = self.ok(self.extract(**self.tokens(fl="t2")))
        self.assertEqual(out.count("rebuilding its substance only"), 2, out)
        hb2 = self.processing("HB2")
        self.assertEqual(hb2["substance_rebuild"], "fl:t2")
        self.assertNotIn("substance_rebuild_failed", hb2)

    def test_rebuilds_come_after_new_and_changed_bills(self):
        # review of #645, 3: a rebuild the builder fails on can't hold up a bill with new work
        self.ok(self.extract(**self.tokens()))
        md = self.ws / BILLS / "HB2" / "metadata.json"
        d = json.loads(md.read_text())
        d["_processing"].pop("text_extraction_latest_update")  # new work for HB2: extract it again
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", "HB2 needs extracting")
        git(self.ws, "push", "-q", "origin", "main")
        rc, out, last = self.extract(SUBSTANCE_PYTHON=self.fails_on("HB1"), **self.tokens(fl="t1"))
        self.assertNotEqual(rc, 0, out)  # HB1's rebuild failed
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertLess(out.index("HB2: No extraction timestamp - processing"), out.index("🔁 Rebuilding 1 bill(s)"))
        hb2 = self.processing("HB2")
        self.assertIn("text_extraction_latest_update", hb2)  # HB2's work is saved
        self.assertEqual(hb2["substance_rebuild"], "fl:t1")  # extracted under the new token: no rebuild needed
        # HB1 was its batch's only rebuild: HB2, built this run, is the control; it builds, so HB1 is marked
        self.assertIn("Checking the builder on HB2 (a control build: nothing is committed)", out)
        self.assertEqual(self.processing("HB1")["substance_rebuild_failed"], "fl:t1")

    def test_an_unavailable_bill_is_rebuilt_without_retrying_its_download(self):
        self.ok(self.extract(**self.tokens()))
        md = self.ws / BILLS / "HB2" / "metadata.json"
        d = json.loads(md.read_text())
        d["_processing"].pop("text_extraction_latest_update")
        mark = {"reason": "dead link", "checked_at": datetime.utcnow().isoformat() + "Z", "from_logs_update": "",
                "from_content_update": ""}
        d["_processing"]["text_extraction_unavailable"] = mark
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", "HB2 marked unavailable")
        git(self.ws, "push", "-q", "origin", "main")
        asked = len(self.site.asked)
        out = self.ok(self.extract(**self.tokens(fl="t1")))
        self.assertIn("HB2: substance settings changed (fl:t1) - rebuilding its substance only", out)
        self.assertEqual(len(self.site.asked), asked)  # not retried
        got = self.processing("HB2")
        self.assertEqual(got["text_extraction_unavailable"], mark)  # still marked, as it was
        self.assertNotIn("text_extraction_latest_update", got)
        self.assertEqual(got["substance_rebuild"], "fl:t1")

    def add_version_without_a_stamp(self, bill, mark_unavailable=False):
        """The scraper added a version with no new action, before format stamped content changes: extract skips it."""
        md = self.ws / BILLS / bill / "metadata.json"
        d = json.loads(md.read_text())
        d["versions"].append({"note": "Amended", "date": "2027-02-01",
                              "links": [{"url": f"{self.site.url}/{bill}-v2.xml", "media_type": "text/xml"}]})
        if mark_unavailable:
            d["_processing"].pop("text_extraction_latest_update")
            d["_processing"]["text_extraction_unavailable"] = {
                "reason": "dead link", "checked_at": datetime.utcnow().isoformat() + "Z", "from_logs_update": "",
                "from_content_update": ""}
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", f"{bill} gained a version, no new action, no stamp")
        git(self.ws, "push", "-q", "origin", "main")

    def test_a_rebuild_marks_versions_not_held_and_the_next_extract_fetches_them(self):
        self.ok(self.extract(**self.tokens()))
        self.add_version_without_a_stamp("HB1")
        out = self.ok(self.extract(**self.tokens()))
        self.assertIn("HB1: Already extracted - skipping", out)  # the gap: nothing says it changed
        self.assertNotIn("rebuilding", out)
        asked, files_tip = len(self.site.asked), git(self.repo.bare, "rev-parse", fb.REF)
        env = self.tokens(fl="t1")
        out = self.ok(self.extract(**env))
        self.assertIn("HB1: 1 version(s) not downloaded yet (Amended) - the next extract tries once to fetch them", out)
        self.assertNotIn("HB2: 1 version", out)
        self.assertIn("of those, with versions not downloaded yet (the next extract tries once to fetch them): 1", out)
        self.assertEqual(len(self.site.asked), asked)  # the rebuild itself downloads nothing
        self.assertEqual(git(self.repo.bare, "rev-parse", fb.REF), files_tip)
        got = self.processing("HB1")
        self.assertEqual(got["text_extraction_from_content_update"], "versions-not-held")
        self.assertEqual(got["substance_rebuild"], "fl:t1")
        self.assertEqual(self.processing("HB2").get("text_extraction_from_content_update"), "")
        line = [json.loads(l) for l in self.repo.show("main", f"{BILLS}/HB1/substance.jsonl").splitlines()]
        self.assertEqual([l["status"] for l in line if l.get("label") == "Amended" and l["source"] == "state_text"],
                         ["link_only"])
        # the next normal extract: down the full path, the new version downloaded once, the real stamp back
        out = self.ok(self.extract(**env))
        self.assertIn("HB1: Versions not downloaded yet (found by a substance rebuild) - processing", out)
        self.assertIn("HB2: Already extracted - skipping", out)
        self.assertNotIn("rebuilding", out)
        self.assertEqual(self.site.asked[asked:], ["/HB1-v2.xml"])
        got = self.processing("HB1")
        self.assertEqual(got["text_extraction_from_content_update"], "")
        line = [json.loads(l) for l in self.repo.show("main", f"{BILLS}/HB1/substance.jsonl").splitlines()]
        self.assertEqual([l["status"] for l in line if l.get("label") == "Amended" and l["source"] == "state_text"],
                         ["have"])
        # and a night after that marks and fetches nothing
        main = git(self.repo.bare, "rev-parse", "main")
        out = self.ok(self.extract(**env))
        self.assertEqual(out.count("Already extracted - skipping"), 2, out)
        self.assertNotIn("not downloaded yet", out)
        self.assertEqual(self.site.asked[asked:], ["/HB1-v2.xml"])
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), main)

    # Review of #645, 10: a failure that isn't the bill's fault must not mark bills "don't try again"

    def assert_nothing_marked_and_the_next_night_rebuilds_both(self, env):
        for b in ("HB1", "HB2"):
            got = self.processing(b)
            self.assertNotIn("substance_rebuild_failed", got)
            self.assertNotIn("substance_rebuild", got)
        out = self.ok(self.extract(**env))  # the builder works again: both rebuilt
        self.assertEqual(out.count("rebuilding its substance only"), 2, out)
        self.assertEqual({self.processing(b)["substance_rebuild"] for b in ("HB1", "HB2")}, {"fl:t1"})

    def test_a_builder_killed_by_a_signal_stops_extract_and_marks_nothing(self):
        self.ok(self.extract(**self.tokens()))
        killed = self.builder("builder-killed", "kill -KILL $$")  # as an out-of-memory kill
        env = self.tokens(fl="t1")
        rc, out, last = self.extract(SUBSTANCE_PYTHON=killed, **env)
        self.assertNotEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("::error::Extraction stopped: the substance builder was killed by signal 9", out)
        self.assertNotIn("building them one at a time", out)
        self.assert_nothing_marked_and_the_next_night_rebuilds_both(env)

    def test_a_builder_that_fails_on_every_rebuild_stops_extract_and_marks_nothing(self):
        self.ok(self.extract(**self.tokens()))
        env = self.tokens(fl="t1")
        rc, out, last = self.extract(SUBSTANCE_PYTHON=self.builder("builder-fails", "exit 1"), **env)
        self.assertNotEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("building them one at a time", out)
        self.assertIn("Checking the builder on", out)  # the other bill, the control, fails too
        self.assertIn("::error::Extraction stopped: the substance builder failed on", out)
        self.assertIn("its session has no other bill that builds", out)
        self.assertNotIn("its rebuild failed", out)
        self.assert_nothing_marked_and_the_next_night_rebuilds_both(env)

    def test_a_broken_bill_alone_in_its_batch_is_marked_after_a_control_build(self):
        # organiser's review of #645, 13: alone in its batch, a broken bill stopped extract every night
        self.ok(self.extract(**self.tokens()))
        main_before = {b: self.repo.show("main", f"{BILLS}/{b}/substance.jsonl") for b in ("HB1", "HB2")}
        env = self.tokens(fl="t1")
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", SUBSTANCE_PYTHON=self.fails_on("HB1"), **env)
        self.assertNotEqual(rc, 0, out)  # an error tonight, named
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("Checking the builder on HB2 (a control build: nothing is committed)", out)
        self.assertIn("HB1: its rebuild failed", out)
        self.assertIn("HB1 (rebuild)", out)
        self.assertEqual(self.processing("HB1")["substance_rebuild_failed"], "fl:t1")
        self.assertEqual(self.repo.show("main", f"{BILLS}/HB1/substance.jsonl"), main_before["HB1"])
        self.assertEqual(self.processing("HB2")["substance_rebuild"], "fl:t1")  # rebuilt for real, once
        out = self.ok(self.extract(SUBSTANCE_PYTHON=self.fails_on("HB1"), **env))  # the next night: green
        self.assertNotIn("rebuilding", out)

    def test_a_rebuild_whose_bill_cant_be_read_is_an_error_and_the_rest_are_rebuilt(self):
        # review of #645, 11: one bill's error stopped every rebuild after it, every night
        self.ok(self.extract(**self.tokens()))
        md = self.ws / BILLS / "HB1" / "metadata.json"
        d = json.loads(md.read_text())
        d["versions"][0]["note"] = None
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", "HB1: a version with a null note")
        git(self.ws, "push", "-q", "origin", "main")
        env = self.tokens(fl="t1")
        rc, out, last = self.extract(**env)
        self.assertNotEqual(rc, 0, out)  # an error tonight, named
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("HB1 (rebuild)", out)
        self.assertEqual(self.processing("HB2")["substance_rebuild"], "fl:t1")  # the rest go on
        hb1 = self.processing("HB1")
        self.assertNotIn("substance_rebuild", hb1)
        self.assertNotIn("substance_rebuild_failed", hb1)  # not the builder's failure: tried again next run
        self.assertIn("Rebuilt for new settings (substance only, nothing downloaded): 1", out)
        rc, out, last = self.extract(**env)
        self.assertIn("HB1: substance settings changed (fl:t1) - rebuilding its substance only", out)
        self.assertNotIn("HB2: substance settings changed", out)

    def test_a_bill_whose_rebuild_fails_isnt_counted_as_having_versions_to_fetch(self):
        # organiser's review of #645, 12
        self.ok(self.extract(**self.tokens()))
        self.add_version_without_a_stamp("HB1")
        rc, out, last = self.extract(SUBSTANCE_PYTHON=self.fails_on("HB1"), **self.tokens(fl="t1"))
        self.assertNotEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("HB1: 1 version(s) not downloaded yet", out)  # found, then its rebuild failed
        self.assertIn("HB1: its rebuild failed", out)  # HB2 built, so HB1 is marked
        self.assertIn("Rebuilt for new settings (substance only, nothing downloaded): 1", out)
        self.assertNotIn("of those, with versions not downloaded yet", out)
        hb1 = self.processing("HB1")
        self.assertEqual(hb1["substance_rebuild_failed"], "fl:t1")
        self.assertNotEqual(hb1.get("text_extraction_from_content_update"), "versions-not-held")

    def test_bills_marked_on_earlier_runs_count_towards_the_cap(self):
        # Sartaj's review of #645 at 32758f3, 14, end to end with a cap of 1 (EXTRACT_MAX_MARKS)
        self.ok(self.extract(**self.tokens()))
        env = {**self.tokens(fl="t1"), "EXTRACT_MAX_MARKS": "1"}
        rc, out, last = self.extract(SUBSTANCE_PYTHON=self.fails_on("HB1"), **env)
        self.assertNotEqual(rc, 0, out)
        self.assertEqual(self.processing("HB1")["substance_rebuild_failed"], "fl:t1")  # 1 mark: the cap
        # HB2 needs a rebuild again, and now breaks too: HB1's mark from the last run fills the cap
        md = self.ws / BILLS / "HB2" / "metadata.json"
        d = json.loads(md.read_text())
        d["_processing"].pop("substance_rebuild")
        write(md, json.dumps(d, indent=2) + "\n")
        git(self.ws, "commit", "-qam", "HB2: no token recorded")
        git(self.ws, "push", "-q", "origin", "main")
        both = self.builder("builder-fails-both", 'prev=""\nfor a; do [ "$prev" = --bills ] && grep -qxE "HB1|HB2" "$a" && exit 1; prev=$a; done')
        rc, out, last = self.extract(SUBSTANCE_PYTHON=both, **env)
        self.assertNotEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("HB1: Already extracted - skipping", out)  # skipped, and counted
        self.assertIn("::error::Extraction stopped: the substance builder failed on", out)
        self.assertIn("1 bills are marked already for this token (fl:t1)", out)
        self.assertNotIn("Checking the builder on", out)
        self.assertNotIn("substance_rebuild_failed", self.processing("HB2"))  # left for the next run

    def test_a_rebuild_leaves_an_unavailable_bill_to_its_own_recheck(self):
        self.ok(self.extract(**self.tokens()))
        self.add_version_without_a_stamp("HB2", mark_unavailable=True)
        asked = len(self.site.asked)
        out = self.ok(self.extract(**self.tokens(fl="t1")))
        self.assertIn("HB2: substance settings changed (fl:t1) - rebuilding its substance only", out)
        self.assertNotIn("not downloaded yet", out)
        self.assertEqual(len(self.site.asked), asked)
        self.assertNotEqual(self.processing("HB2").get("text_extraction_from_content_update"), "versions-not-held")
        out = self.ok(self.extract(**self.tokens(fl="t1")))
        self.assertIn("HB2: Marked unavailable (dead link, checked 0d ago) - skipping", out)
        self.assertEqual(len(self.site.asked), asked)


# MP SLB24-01's T.L.L. 24-03: the URL's last part alone is 265 bytes ([Errno 36] File name too long, 12-29/30).
# The same name in actions/substance/test_build.py: the builder's copy of the rule must agree.
MP_LONG_URL = "https://cnmileg.net/documents/files/23rd%20update/TLL%2024-3%20(SLB%2024-01%20D1%20To%20amend%20the%20Tinian%20Local%20Law%2021-09%20to%20provide%20for%20regulatorily%20compliant%20internt%20gaming%3B%20to%20authorize%20the%20establishment%20of%20the%20Tinian%20Stable%20Token%3B%20and%20for%20other%20purposes).pdf"
MP_CAPPED = "TLL%2024-3%20(SLB%2024-01%20D1%20To%20amend%20the%20Tinian%20Local%20Law%2021-09%20to%20provide%20for%20regulatorily%20compliant%20internt%20gaming%3B%20to%20authorize%20the%20establishment%20of%20the%20Tinian%20Stable%20Token%3_81c36096ad61.pdf"


class GuardEndToEnd(unittest.TestCase):
    """A file over the limit that extract's own size check didn't see (another step wrote it in the scratch folder):
    the guard keeps it out of refs/govbot/files and takes it out of the scratch folder, so main's substance line never
    points at an original the server lacks; it is listed with its version's link, and its copy kept on the release
    (review of #733 at bfb875e, should-fix 1). In process, with the real builder and save.sh; GitHub faked."""

    SITE = "https://example.org"

    def setUp(self):
        from unittest import mock
        from utils import too_big
        import test_too_big as ttb
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.repo = Repo(self.root, self.SITE)
        self.ws = self.repo.checkout()
        self.view_dir = self.root / "view.git"
        self.tb, self.ttb = too_big, ttb
        self.gh = ttb.FakeGitHub()
        for p in (mock.patch.object(too_big, "LIMIT", 150),
                  mock.patch.object(too_big, "keeper_for", side_effect=lambda ws: (ttb.keeper(self.gh), None)),
                  mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(self.root / "summary.md")})):
            p.start()
            self.addCleanup(p.stop)
        too_big._SPOOLED_NOW.clear()
        self.addCleanup(too_big._SPOOLED_NOW.clear)
        self.name = create_safe_filename(f"{self.SITE}/HB2.xml", "Introduced", "xml")
        self.body = xml("HB2 as introduced, said at length " * 3).encode()
        self.assertGreater(len(self.body), 150)

    def run_extract(self, write_big=True):
        """One run, as main.py drives TwoBranch: HB2's version written in scratch by "another step"; then the save."""
        from utils import two_branch as tbm
        import io
        from contextlib import redirect_stdout, redirect_stderr
        view = fb.FilesView.open(self.view_dir, self.repo.url, self.ws)
        tb = tbm.TwoBranch(self.ws, view, self.root / "scratch", made_by=MADE_BY, save_script=SAVE,
                           save_args=["--state", ST, "--view", str(self.view_dir)], build_every=1000,
                           checkpoint_seconds=10 ** 9)
        out = io.StringIO()
        with redirect_stdout(out), redirect_stderr(out):
            if write_big:
                md = self.ws / BILLS / "HB2" / "metadata.json"
                d = tb.files_dir(md)
                write(d / self.name, self.body)
                write(d / self.name.replace(".xml", "_extracted.txt"), "HB2 as introduced, in its own words.\n")
                tb.done(md)
            tb.finish()
        r = save(self.ws, self.view_dir)
        self.assertEqual(r.returncode, 0, out.getvalue() + r.stdout + r.stderr)
        return out.getvalue()

    def line(self):
        lines = [json.loads(x) for x in self.repo.show("main", f"{BILLS}/HB2/substance.jsonl").decode().splitlines()]
        [intro] = [l for l in lines if l["version"] == "Introduced" and l["source"] == "state_text"]
        return intro

    def spooled(self):
        return sorted(p.name for p in self.tb.spool_dir(self.ws).rglob("*") if p.is_file())

    def test_the_guard_takes_it_out_and_the_line_points_at_the_kept_copy(self):
        out = self.run_extract()
        path = f"{BILLS}/HB2/files/{self.name}"
        self.assertIn(f"::error::{path} is {len(self.body)} bytes", out)
        files = self.repo.tree(fb.REF)
        self.assertNotIn(path, files)
        self.assertIn(path.replace(".xml", "_extracted.txt"), files)
        [e] = [json.loads(x) for x in self.repo.show("main", self.tb.LIST).splitlines()]
        self.assertEqual((e["url"], e["version"], e["path"], e["found_by"], e["text_kept"], e["kept_sha256_verified"]),
                         (f"{self.SITE}/HB2.xml", "Introduced", path, "files guard", True, True))
        intro = self.line()
        self.assertEqual(intro["status"], "have")
        self.assertEqual(intro["original"]["branch"], "release")
        self.assertEqual((intro["original"]["url"], intro["original"]["sha256"]), (e["kept_at"], hashlib.sha256(self.body).hexdigest()))
        self.assertIsNone(intro["link"])
        self.assertIn("as a download on the repo's releases page", intro["caveats"][-1]["says"])
        self.assertEqual(self.spooled(), [])  # kept: gone from the spool too
        self.assertEqual(self.gh.assets[0]["size"], len(self.body))

    def test_a_failed_upload_leaves_no_pointer_and_the_spool_tries_again_next_run(self):
        self.gh.fail_upload = True
        self.run_extract()
        intro = self.line()
        self.assertEqual((intro["status"], intro["original"], intro["link"]), ("have", None, f"{self.SITE}/HB2.xml"))
        self.assertIn("this one's copy isn't kept yet (the upload failed", intro["caveats"][-1]["says"])
        self.assertEqual(self.spooled(), [self.name])
        self.assertNotIn(f"{BILLS}/HB2/files/{self.name}", self.repo.tree(fb.REF))
        # the next run (nothing new written): the spool's file is uploaded, and HB2 built again, pointing at it
        self.tb._SPOOLED_NOW.clear()
        self.gh.fail_upload = False
        self.run_extract(write_big=False)
        self.assertEqual(self.spooled(), [])
        self.assertEqual([e["kept_sha256_verified"] for e in map(json.loads, self.repo.show("main", self.tb.LIST).splitlines())],
                         [False, True])
        self.assertEqual(self.line()["original"]["branch"], "release")
        self.assertNotIn(self.tb.ERRORS, self.repo.tree("main"))


class FileNames(unittest.TestCase):
    def test_a_name_too_long_for_the_filesystem_is_cut_with_a_hash(self):
        name = create_safe_filename(MP_LONG_URL, "T.L.L. 24-03", "pdf")
        self.assertEqual(name, MP_CAPPED)
        self.assertLessEqual(len(name.encode()), 255)
        self.assertLessEqual(len(name.replace(".pdf", "_extracted.txt").encode()), 255)  # its text's name too

    def test_names_that_fit_are_kept_as_they_are(self):
        # every file already held has such a name: none is fetched again under a new one
        self.assertEqual(create_safe_filename("https://cnmileg.net/documents/senate/sen_lb/24/24-01.pdf", "SLB 24-01", "pdf"),
                         "24-01_SLB_24_01.pdf")
        self.assertEqual(create_safe_filename("https://example.org/", "", "html"), "bill_content.html")
        fits = "x" * (255 - len("_extracted.txt")) + ".pdf"  # its text's name is exactly 255 bytes
        self.assertEqual(create_safe_filename(f"https://example.org/{fits}", "", "pdf"), fits)
        over = "x" * (256 - len("_extracted.txt")) + ".pdf"
        self.assertNotEqual(create_safe_filename(f"https://example.org/{over}", "", "pdf"), over)

    def test_long_names_that_share_a_start_stay_apart_and_utf8_is_cut_whole(self):
        a = create_safe_filename("https://example.org/" + "é" * 200 + "A.pdf", "", "pdf")
        b = create_safe_filename("https://example.org/" + "é" * 200 + "B.pdf", "", "pdf")
        self.assertNotEqual(a, b)
        for n in (a, b):
            n.encode("utf-8")  # no half character
            self.assertTrue(n.endswith(".pdf"))
            self.assertLessEqual(len(n.replace(".pdf", "_extracted.txt").encode()), 255)


if __name__ == "__main__":
    unittest.main()


class SkipCheck(unittest.TestCase):
    """should_skip_bill_for_text_extraction in two-branch mode: versions, not clocks, once the version is known."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.bill = Path(self.tmp.name) / "HB1"
        write(self.bill / "substance.jsonl", "{}\n")

    def tearDown(self):
        self.tmp.cleanup()

    def skips(self, processing, two_branch=True):
        from utils.text_extraction import should_skip_bill_for_text_extraction
        write(self.bill / "metadata.json", json.dumps({"identifier": "HB1", "_processing": processing}))
        return should_skip_bill_for_text_extraction(self.bill / "metadata.json", two_branch=two_branch)

    def test_extracted(self):
        stamp = {"text_extraction_latest_update": "2027-01-10T10:00:00Z"}
        # the version extracted is the bill's current one
        self.assertTrue(self.skips({"logs_latest_update": "2027-01-10T09:00:00Z", **stamp,
                                    "text_extraction_from_logs_update": "2027-01-10T09:00:00Z"}))
        # another version, though its time is earlier than the stamp
        self.assertFalse(self.skips({"logs_latest_update": "2027-01-10T09:00:00Z", **stamp,
                                     "text_extraction_from_logs_update": "2027-01-10T08:00:00Z"}))
        # a version without a logs time is recorded as "": the same, or a first logged one
        self.assertTrue(self.skips({**stamp, "text_extraction_from_logs_update": ""}))
        self.assertFalse(self.skips({"logs_latest_update": "2027-01-10T09:00:00Z", **stamp,
                                     "text_extraction_from_logs_update": ""}))
        # extracted before the version was recorded: the clock rule
        self.assertTrue(self.skips({"logs_latest_update": "2027-01-10T09:00:00Z", **stamp}))
        self.assertFalse(self.skips({"logs_latest_update": "2027-01-10T11:00:00Z", **stamp}))
        # the old layout never reads the version
        os.remove(self.bill / "substance.jsonl")
        write(self.bill / "files" / "a_extracted.txt", "words")
        self.assertTrue(self.skips({"logs_latest_update": "2027-01-10T09:00:00Z", **stamp,
                                    "text_extraction_from_logs_update": "2027-01-10T08:00:00Z"}, two_branch=False))

    def test_content_changed(self):
        stamp = {"logs_latest_update": "2027-01-10T09:00:00Z", "text_extraction_latest_update": "2027-01-10T10:00:00Z",
                 "text_extraction_from_logs_update": "2027-01-10T09:00:00Z"}
        # never stamped by format, extracted before the stamp existed: not rebuilt for it
        self.assertTrue(self.skips(stamp))
        self.assertTrue(self.skips({**stamp, "text_extraction_from_content_update": ""}))
        # format stamped a change: rebuilt, whether the extraction recorded no stamp or another one
        self.assertFalse(self.skips({**stamp, "content_latest_update": "2027-01-11T09:00:00Z"}))
        self.assertFalse(self.skips({**stamp, "content_latest_update": "2027-01-11T09:00:00Z",
                                     "text_extraction_from_content_update": "2027-01-10T09:00:00Z"}))
        # the one extracted
        self.assertTrue(self.skips({**stamp, "content_latest_update": "2027-01-11T09:00:00Z",
                                    "text_extraction_from_content_update": "2027-01-11T09:00:00Z"}))
        # extracted under the clock rule (no logs version recorded): the content stamp still counts
        clock = {k: v for k, v in stamp.items() if k != "text_extraction_from_logs_update"}
        self.assertFalse(self.skips({**clock, "content_latest_update": "2027-01-11T09:00:00Z"}))
        # the old layout never reads it
        os.remove(self.bill / "substance.jsonl")
        write(self.bill / "files" / "a_extracted.txt", "words")
        self.assertTrue(self.skips({**stamp, "content_latest_update": "2027-01-11T09:00:00Z"}, two_branch=False))

    def test_unavailable_and_content_changed(self):
        recent = datetime.utcnow().isoformat() + "Z"
        mark = lambda **v: {"logs_latest_update": "2020-01-10T09:00:00Z", "text_extraction_unavailable":
                            {"reason": "dead link", "checked_at": recent, "from_logs_update": "2020-01-10T09:00:00Z", **v}}
        self.assertTrue(self.skips(mark()))
        self.assertFalse(self.skips({**mark(), "content_latest_update": "2027-01-11T09:00:00Z"}))
        self.assertTrue(self.skips({**mark(from_content_update="2027-01-11T09:00:00Z"),
                                    "content_latest_update": "2027-01-11T09:00:00Z"}))
        old_mark = {"logs_latest_update": "2020-01-10T09:00:00Z",
                    "text_extraction_unavailable": {"reason": "dead link", "checked_at": recent}}
        self.assertFalse(self.skips({**old_mark, "content_latest_update": "2027-01-11T09:00:00Z"}))

    def test_unavailable(self):
        recent = datetime.utcnow().isoformat() + "Z"
        mark = lambda **v: {"text_extraction_unavailable": {"reason": "dead link", "checked_at": recent, **v}}
        self.assertTrue(self.skips({"logs_latest_update": "2020-01-10T09:00:00Z",
                                    **mark(from_logs_update="2020-01-10T09:00:00Z")}))
        self.assertFalse(self.skips({"logs_latest_update": "2020-01-10T09:00:00Z",
                                     **mark(from_logs_update="2020-01-10T08:00:00Z")}))
        self.assertTrue(self.skips({"logs_latest_update": "2020-01-10T09:00:00Z", **mark()}))  # the clock rule
        self.assertTrue(self.skips(mark(from_logs_update="")))
        self.assertFalse(self.skips({"logs_latest_update": "2020-01-10T09:00:00Z", **mark(from_logs_update="")}))

    def test_a_successful_extraction_clears_the_unavailable_mark(self):
        from utils.text_extraction import update_text_extraction_timestamp, mark_bill_unavailable
        md = self.bill / "metadata.json"
        for two_branch in (True, False):
            write(md, json.dumps({"identifier": "HB1"}))
            mark_bill_unavailable(md, "dead link", "2027-01-01T00:00:00Z", *([None] if two_branch else []))
            got = json.loads(md.read_text())["_processing"]["text_extraction_unavailable"]
            self.assertEqual(got.get("from_logs_update"), "" if two_branch else None)
            self.assertEqual(got.get("from_content_update"), "" if two_branch else None)
            update_text_extraction_timestamp(md, "2027-01-02T00:00:00Z", *([None] if two_branch else []))
            got = json.loads(md.read_text())["_processing"]
            # two-branch mode clears it; the old layout is left as it was
            self.assertEqual("text_extraction_unavailable" in got, not two_branch)


class RebuildOneByOne(unittest.TestCase):
    """TwoBranch.flush rebuilding a failed batch one bill at a time, with control builds (review of #645, 10 and
    13), and a stand-in builder."""

    def flush(self, fails, n=5, batch=None, before=0, unreadable=()):
        """n bills in one session; `batch` (numbers, default all) fails as a batch and is rebuilt one by one. The
        builder fails on any bill in `fails` ("all": every bill). `before`: bills marked under the token on earlier
        runs; `unreadable`: bills whose metadata.json isn't JSON. Returns (stopped, built alone, controls, marked)."""
        import collections
        from utils import two_branch as tb
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        ws = Path(tmp.name)
        names = [f"HB{i}" for i in range(1, n + 1)]
        for b in names:
            write(ws / BILLS / b / "metadata.json", "{" if b in unreadable else json.dumps({"_processing": {}}))
        built, controls = [], []
        broken = lambda name: fails == "all" or name in fails

        class Stub(tb.TwoBranch):
            def __init__(self):  # no view, no builder: only what flush uses
                self.workspace, self.scratch, self.isolate = ws, ws / "scratch", True
                self.touched = [f"{BILLS}/HB{i}" for i in (batch or range(1, n + 1))]
                self.stamps, self.rebuild_failed, self.last_built, self.control_failed = {}, [], {}, set()
                self.marks = collections.Counter({"fl:t1": before})
                self.view = type("View", (), {"release": lambda *a: None, "materialize": lambda *a: None})()

            def token_for(self, metadata_file):
                return "fl:t1"

            def _flush_touched(self):
                if len(self.touched) > 1:
                    raise tb.BuildFailed("the batch failed")
                name = self.touched[0].rsplit("/", 1)[1]
                if broken(name):
                    raise tb.BuildFailed(f"{name} failed")
                built.append(name)
                self.last_built[(ST, SESS)] = self.touched[0]
                self.touched = []

            def build(self, out, st, sess, names_, files_root=None):  # control builds only
                controls.append(names_[0])
                if broken(names_[0]):
                    raise tb.BuildFailed(f"{names_[0]} failed")

        tw = Stub()
        try:
            tw.flush()
            stopped = None
        except tb.StepFailed as e:
            self.assertNotIsInstance(e, tb.BuildFailed)
            stopped = str(e)
        marked = [b for b in names if b not in unreadable and
                  "substance_rebuild_failed" in json.loads((ws / BILLS / b / "metadata.json").read_text())["_processing"]]
        self.assertEqual(marked, sorted((b.rsplit("/", 1)[1] for b, _ in tw.rebuild_failed), key=names.index))
        return stopped, built, controls, marked

    def test_a_broken_bill_alone_in_its_batch_is_marked(self):
        stopped, built, controls, marked = self.flush({"HB1"}, n=3, batch=[1])
        self.assertIsNone(stopped)
        self.assertEqual(len(controls), 1)  # one other bill of the session builds
        self.assertEqual(marked, ["HB1"])

    def test_three_broken_neighbours_are_marked_and_the_bills_after_them_build(self):
        stopped, built, controls, marked = self.flush({"HB1", "HB2", "HB3"})
        self.assertIsNone(stopped)
        self.assertEqual(marked, ["HB1", "HB2", "HB3"])
        self.assertEqual(built, ["HB4", "HB5"])
        self.assertLessEqual(len(controls), 5)  # a control that builds is used again: no new search

    def test_the_last_bill_built_is_the_control(self):
        stopped, built, controls, marked = self.flush({"HB3"})
        self.assertEqual(controls, ["HB2"])
        self.assertEqual(marked, ["HB3"])

    def test_a_builder_that_always_fails_stops_and_marks_nothing(self):
        stopped, built, controls, marked = self.flush("all")
        self.assertIn("failed on " + BILLS + "/HB1 alone, and on 3 other bills of its session", stopped)
        self.assertEqual(len(controls), 3)
        self.assertEqual((built, marked), ([], []))

    def test_marks_stop_at_the_cap_and_the_next_run_marks_none(self):
        # Sartaj's review of #645 at 32758f3, 14: a mistake that breaks only some bills (all but the first) marked 59
        broken = {f"HB{i}" for i in range(2, 61)}
        stopped, built, controls, marked = self.flush(broken, n=60)
        self.assertIn("10 bills are marked already for this token (fl:t1)", stopped)
        self.assertEqual(built, ["HB1"])
        self.assertEqual(marked, [f"HB{i}" for i in range(2, 12)])  # 10, and HB12 on stay unmarked
        # the next run: the 10 marked are skipped and counted; the first failure stops it, marking none
        stopped, built, controls, marked = self.flush(broken, n=60, batch=range(12, 61), before=10)
        self.assertIn("10 bills are marked already for this token", stopped)
        self.assertEqual((built, controls, marked), ([], [], []))  # not even a control build

    def test_two_broken_bills_among_many_are_marked_and_the_run_goes_on(self):
        stopped, built, controls, marked = self.flush({"HB5", "HB20"}, n=30)
        self.assertIsNone(stopped)
        self.assertEqual(marked, ["HB5", "HB20"])
        self.assertEqual(len(built), 28)

    def test_a_metadata_file_that_cant_be_read_is_no_control(self):
        # Sartaj's review of #645 at 32758f3, 15
        stopped, built, controls, marked = self.flush({"HB1"}, n=3, batch=[1], unreadable={"HB2"})
        self.assertIsNone(stopped)
        self.assertEqual((controls, marked), (["HB3"], ["HB1"]))
        stopped, built, controls, marked = self.flush({"HB1"}, n=2, batch=[1], unreadable={"HB2"})
        self.assertIn("its session has no other bill that builds (none to try)", stopped)

    def test_a_bill_with_no_other_bill_to_check_on_stops_and_marks_nothing(self):
        stopped, built, controls, marked = self.flush({"HB1"}, n=1)
        self.assertIn("its session has no other bill that builds (none to try)", stopped)
        self.assertEqual(marked, [])


class RebuildTokens(unittest.TestCase):
    def test_tokens_from_states_json(self):
        from utils.two_branch import rebuild_tokens, rebuild_token
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "states.json"
            write(p, json.dumps({"_about": "words", "_rebuild": "b1", "nj": {"rebuild": "n1", "fields": {}}, "ny": {}}))
            tokens = rebuild_tokens(p)
        self.assertEqual(tokens, {"": "b1", "nj": "n1", "ny": ""})
        self.assertEqual(rebuild_token(tokens, "nj"), "all:b1 nj:n1")
        self.assertEqual(rebuild_token(tokens, "ny"), "all:b1")
        self.assertEqual(rebuild_token({"": "", "nj": "n1"}, "nj"), "nj:n1")
        self.assertEqual(rebuild_token({"": ""}, "fl"), "")

    def test_tokens_for_some_sessions(self):
        from utils.two_branch import rebuild_tokens, rebuild_token
        tokens = {"": "b1", "nj": {"*": "n1", "222": "n2"}, "ny": {"2025-2026": "y1"}}
        self.assertEqual(rebuild_token(tokens, "nj", "222"), "all:b1 nj/222:n2")
        self.assertEqual(rebuild_token(tokens, "nj", "221"), "all:b1 nj:n1")  # "*": as the string was
        self.assertEqual(rebuild_token(tokens, "ny", "2025-2026"), "all:b1 ny/2025-2026:y1")
        self.assertEqual(rebuild_token(tokens, "ny", "2027-2028"), "all:b1")  # no "*": none of its own
        self.assertEqual(rebuild_token({"": {"119": "u1"}}, "usa", "119"), "all/119:u1")
        self.assertEqual(rebuild_token({"": "", "nj": "n1"}, "nj", "222"), "nj:n1")  # a string: every session
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "states.json"
            write(p, json.dumps({"nj": {"rebuild": {"*": "n1", "222": "n2"}}}))
            self.assertEqual(rebuild_tokens(p), {"": "", "nj": {"*": "n1", "222": "n2"}})
            for bad in ({"nj": {"rebuild": {"222": 5}}}, {"nj": {"rebuild": 5}}, {"_rebuild": ["x"]},
                        {"nj": {"rebuild": {"222": "n2"}}}, {"_rebuild": {"119": "u1"}}):  # no "*": refused
                write(p, json.dumps(bad))
                with self.assertRaises(ValueError):
                    rebuild_tokens(p)

    @staticmethod
    def token_problems(tokens):
        """What's wrong with these tokens against jurisdictions.yml: a state that isn't one, a session that isn't one."""
        import yaml
        states = yaml.safe_load((HERE.parent / "pipeline-manager" / "jurisdictions.yml").read_text())["states"]
        real = {st: {str(s["id"]) for s in v.get("sessions") or []} | {str(s) for s in (v.get("old_repos") or {}).get("sessions") or []}
                for st, v in states.items()}
        problems = []
        for st, v in tokens.items():
            if st and st not in real:
                problems.append(f"states.json has a token for {st!r}, which isn't a jurisdiction")
            if isinstance(v, dict):
                known = real.get(st, set()) if st else set().union(*real.values())
                for s in sorted(set(v) - {"*"} - known):
                    problems.append(f"states.json {st or '_rebuild'}: session {s!r} isn't in jurisdictions.yml")
        return problems

    def test_the_real_states_json_reads(self):
        # review of #645, 4: a token PR changes only states.json; CI runs this for it (validate-snapshots.yml)
        from utils.two_branch import rebuild_tokens
        tokens = rebuild_tokens()  # a token of the wrong type, or a map without "*", raises
        self.assertIn("", tokens)
        self.assertEqual(self.token_problems(tokens), [])

    def test_a_mistyped_session_or_state_is_caught(self):
        self.assertEqual(self.token_problems({"": "", "nj": {"*": "", "222": "x"}, "usa": {"*": "", "119": "y"}}), [])
        self.assertEqual(self.token_problems({"": {"*": "", "2222": "x"}, "nj": {"*": "", "2222": "x"}, "zz": "t"}),
                         ["states.json _rebuild: session '2222' isn't in jurisdictions.yml",
                          "states.json nj: session '2222' isn't in jurisdictions.yml",
                          "states.json has a token for 'zz', which isn't a jurisdiction"])
