#!/usr/bin/env python3
"""Offline tests for govbot extract in a fresh repo (two-branch mode): scripts/save.sh, and extract end to end
against a made-up state site, with the data repo on a local server that allows partial fetches (as GitHub does).

    cd actions/extract && python3 -m unittest test_two_branch

Needs extract's packages and jq; the substance builder also needs jsonschema (SUBSTANCE_PYTHON can name another
Python that has it).
"""
import hashlib
import http.server
import json
import os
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
        git(root, "init", "-q", "--bare", str(self.bare))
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
        git(files, "push", "-q", str(self.bare), "files")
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
        pages = {"/HB1.xml": xml("HB1 as introduced"), "/HB2.xml": xml("HB2 as introduced")}
        site = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                site.asked.append(self.path)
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
        self.files = git(self.repo.bare, "rev-parse", "files")

    def tearDown(self):
        self.tmp.cleanup()

    def unchanged(self):
        self.assertEqual(git(self.repo.bare, "rev-parse", "main"), self.main, "main was pushed")

    def test_a_staged_original_stops_the_save(self):
        write(self.ws / BILLS / "HB2" / "files" / "HB2.pdf", "%PDF")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 4, r.stdout + r.stderr)
        self.assertIn("they belong on the files branch", r.stdout)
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
        write(hook, "#!/bin/sh\nwhile read old new ref; do [ \"$ref\" = refs/heads/files ] && exit 1; done; exit 0\n")
        hook.chmod(0o755)
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 3, r.stdout + r.stderr)
        self.assertIn("so main isn't either", r.stdout)
        self.unchanged()
        hook.unlink()
        r = save(self.ws, self.view.git_dir)  # the next save pushes both, files first
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"{BILLS}/HB2/files/HB2.xml", self.repo.tree("files"))
        self.assertIn(f"{BILLS}/HB2/substance.jsonl", self.repo.tree("main"))

    def test_no_view_means_nothing_on_files_and_main_still_saves(self):
        md = self.ws / BILLS / "HB2" / "metadata.json"
        write(md, md.read_text().replace("A made-up bill HB2", "A made-up bill HB2, retitled"))
        r = save(self.ws, self.root / "no-view.git")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("nothing on the files branch to push", r.stdout)
        self.assertIn(b"retitled", self.repo.show("main", f"{BILLS}/HB2/metadata.json"))
        self.assertEqual(git(self.repo.bare, "rev-parse", "files"), self.files)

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
        ours["_processing"] = {"text_extraction_latest_update": "2027-02-02T00:00:00Z"}
        write(self.ws / md, json.dumps(ours, indent=2))
        write(self.ws / BILLS / "HB1" / "substance.jsonl", '{"ours": 1}\n')
        self.assertEqual(git(self.ws, "rev-parse", "--is-shallow-repository"), "true")
        r = save(self.ws, self.view.git_dir)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        got = json.loads(self.repo.show("main", md))
        self.assertEqual(got["title"], "A retitled bill")
        self.assertEqual(got["_processing"], {"logs_latest_update": "2027-02-01T00:00:00Z",
                                              "text_extraction_latest_update": "2027-02-02T00:00:00Z"})
        self.assertEqual(self.repo.show("main", f"{BILLS}/HB1/substance.jsonl"), b'{"ours": 1}\n')
        self.assertIn(b"More words.", self.repo.show("main", "README.md"))
        self.assertEqual(git(self.ws, "rev-parse", "--is-shallow-repository"), "false")  # main's history fetched
        self.assertEqual(git(self.repo.bare, "rev-parse", "files"), self.files)  # nothing of ours on files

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
        files_before = self.repo.tree("files")
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", EXTRACT_CHECKPOINT_SECONDS="0")
        self.assertEqual(rc, 0, out)
        self.assertEqual(last.returncode, 0, last.stdout + last.stderr)
        self.assertIn("main pushed", out)  # saved at the checkpoints, not only at the end
        self.assertEqual(sorted(self.site.asked), ["/HB1.xml", "/HB2.xml"])  # the filed version wasn't asked for

        files = self.repo.tree("files")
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
                self.assertEqual(hashlib.sha256(self.repo.show("files", o["path"])).hexdigest(), o["sha256"])
            texts = [l for l in lines if l["status"] == "have" and l["how"] == "extracted"]
            self.assertEqual(len(texts), 2 if b == "HB1" else 1)

        # the next run: nothing to do, nothing asked for, nothing pushed
        main, files_tip = git(self.repo.bare, "rev-parse", "main"), git(self.repo.bare, "rev-parse", "files")
        rc, out, last = self.extract()
        self.assertEqual((rc, last.returncode), (0, 0), out + last.stdout + last.stderr)
        self.assertIn("Already extracted - skipping", out)
        self.assertEqual(len(self.site.asked), 2)
        self.assertEqual((git(self.repo.bare, "rev-parse", "main"), git(self.repo.bare, "rev-parse", "files")),
                         (main, files_tip))
        self.assertFalse(list((self.root / "scratch").rglob("*.*")), "scratch copies left behind")

    def test_a_failing_builder_stops_extract_and_commits_nothing_of_its_bills(self):
        rc, out, last = self.extract(EXTRACT_BUILD_EVERY="1", SUBSTANCE_PYTHON=sys.executable + "-missing")
        self.assertNotEqual(rc, 0)
        self.assertIn("Extraction stopped", out)
        self.assertNotIn(f"{BILLS}/HB1/substance.jsonl", self.repo.tree("main"))
        self.assertEqual(len([p for p in self.repo.tree("files") if "/HB1/" in p]), 2)  # only the filed version


if __name__ == "__main__":
    unittest.main()
