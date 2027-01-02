#!/usr/bin/env python3
"""Offline tests for commit.py, on a tiny made-up data repo (TX's session folder, two bills).

    cd actions/substance && python3 test_commit.py
"""
import hashlib, json, os, shutil, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
# No git identity needed on the machine: the commits these tests make (and commit.py/lean.py make) use this one.
for _k, _v in (("AUTHOR_NAME", "t"), ("AUTHOR_EMAIL", "t@example.org"), ("COMMITTER_NAME", "t"),
               ("COMMITTER_EMAIL", "t@example.org")):
    os.environ.setdefault(f"GIT_{_k}", _v)
SESS = json.load(open(f"{HERE}/states.json"))["tx"]["checked_on"]
BILLS = f"country:us/state:tx/sessions/{SESS}/bills"
PDF, PDF_BYTES = "files/HB1_Introduced.pdf", b"%PDF made up"


def git(repo, *a):
    return subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True, check=True).stdout.strip()


class Commit(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = self.tmp.name
        self.repo, self.out = f"{t}/repo", f"{t}/out"
        for b in ("HB1", "HB2"):
            os.makedirs(f"{self.repo}/{BILLS}/{b}/files")
            open(f"{self.repo}/{BILLS}/{b}/metadata.json", "w").write("{}\n")
            open(f"{self.repo}/{BILLS}/{b}/{PDF.replace('HB1', b)}", "wb").write(PDF_BYTES)
            open(f"{self.repo}/{BILLS}/{b}/files/{b}_Introduced_extracted.txt", "w").write("words\n")
        open(f"{self.repo}/README.md", "w").write("# Made-up legislature: a session (892)\n\nText.\n")
        git(t, "init", "-q", "-b", "main", self.repo)
        git(self.repo, "add", "-A")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-q", "-m", "seed")
        self.head = git(self.repo, "rev-parse", "HEAD")
        self.make_out(("HB1", "HB2"))

    def tearDown(self):
        self.tmp.cleanup()

    def make_out(self, bills, docs=(), branch=None, sha=None):
        """One line per bill; with branch, it names the bill's PDF as its original on that branch."""
        for b in bills:
            os.makedirs(f"{self.out}/tx/{SESS}/{b}", exist_ok=True)
            line = {"bill": b, "original": None}
            if branch:
                line["original"] = {"branch": branch, "path": f"{BILLS}/{b}/{PDF.replace('HB1', b)}",
                                    "sha256": sha or hashlib.sha256(PDF_BYTES).hexdigest(), "bytes": len(PDF_BYTES)}
            open(f"{self.out}/tx/{SESS}/{b}/substance.jsonl", "w").write(json.dumps(line) + "\n")
        json.dump({"bills": len(bills), "lines": len(bills), "made_by": "govbot substance builder abc", "limit": None,
                   "repo_commit": self.head, "repo_changes": 0},
                  open(f"{self.out}/tx.stats.json", "w"))
        json.dump({"ok": True, "files": len(bills), "lines": len(bills), "originals": {"rehash": "all"},
                   "made_by": ["govbot substance builder abc"]}, open(f"{self.out}/tx.checks.json", "w"))
        if docs:
            os.makedirs(f"{self.out}/blobs", exist_ok=True)
            files = []
            for path, data in docs:
                sha = hashlib.sha256(data).hexdigest()
                open(f"{self.out}/blobs/{sha}", "wb").write(data)
                files.append({"path": path, "blob": sha, "bytes": len(data)})
            json.dump({"blobs": f"{self.out}/blobs", "files": files}, open(f"{self.out}/tx.documents.json", "w"))

    def run_commit(self, branch="substance-pilot", *more):
        return subprocess.run([sys.executable, "-I", f"{HERE}/commit.py", "tx", "--repo", self.repo, "--out", self.out,
                               "--branch", branch, *more], capture_output=True, text=True)

    def run_readme(self, onto, branch, *more):
        return subprocess.run([sys.executable, "-I", f"{HERE}/lean.py", "tx", "--repo", self.repo,
                               "--readme-onto", onto, "--readme-branch", branch, *more], capture_output=True, text=True)

    def run_lean(self, files_branch="lean-files", main_branch="lean-main"):
        return subprocess.run([sys.executable, "-I", f"{HERE}/lean.py", "tx", "--repo", self.repo,
                               "--files-branch", files_branch, "--main-branch", main_branch], capture_output=True, text=True)

    def tree(self, rev):
        return set(git(self.repo, "ls-tree", "-r", "--name-only", rev).splitlines())

    def refused(self, r, why):
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn(why, r.stderr)
        self.assertEqual(git(self.repo, "rev-parse", "main"), self.head)

    def test_adds_only(self):
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/files/documents/a.htm", b"<html>a</html>")], branch="main")
        r = self.run_commit()
        self.assertEqual(r.returncode, 0, r.stderr)
        new = json.loads(r.stdout)["commits"]["substance-pilot"]["commit"]
        self.assertEqual(git(self.repo, "rev-parse", "substance-pilot"), new)
        self.assertEqual(git(self.repo, "rev-parse", "main"), self.head)  # main not moved
        diff = git(self.repo, "diff-tree", "-r", "--name-status", self.head, new).splitlines()
        self.assertEqual(sorted(d.split("\t")[0] for d in diff), ["A", "A", "A"])
        self.refused(self.run_commit(), "already exists")  # the branch is never moved

    def test_protected_branch_names_any_case(self):
        for name in ("main", "MAIN", "Main", "files", "Master"):
            self.refused(self.run_commit(name), "must be a new local one")

    def test_folder_differing_only_in_case(self):
        shutil.rmtree(self.out)  # a fresh out: on macOS an existing HB2/ would take the name hb2
        self.make_out(("HB1", "hb2"))  # the repo has HB2/: one folder on macOS
        self.assertTrue(os.path.isdir(f"{self.out}/tx/{SESS}/hb2") and "hb2" in os.listdir(f"{self.out}/tx/{SESS}"))
        self.refused(self.run_commit(), "differ from another only in case")

    def test_file_differing_only_in_case(self):
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/files/documents/A.htm", b"1"),
                                            (f"{BILLS}/HB1/files/documents/a.htm", b"2")])
        self.refused(self.run_commit(), "differ from another only in case")

    def test_a_rebuild_is_refused_as_not_a_first_commit(self):
        # one file per bill, replaced on rebuild: commit.py makes a session's first commit only
        self.make_out(("HB1", "HB2"), branch="main")
        r = self.run_commit()
        self.assertEqual(r.returncode, 0, r.stderr)
        git(self.repo, "merge", "-q", "--ff-only", "substance-pilot")  # the first commit is on main now
        self.head = git(self.repo, "rev-parse", "HEAD")
        self.make_out(("HB1", "HB2"), branch="main")  # rebuilt
        self.refused(self.run_commit("rebuild"), "commit.py makes first commits only")

    def test_originals_on_an_unknown_branch(self):
        self.make_out(("HB1", "HB2"), branch="elsewhere")
        self.refused(self.run_commit(), "only main or files is known")

    def test_nothing_to_commit(self):
        shutil.rmtree(f"{self.out}/tx")
        self.make_out(())
        self.refused(self.run_commit(), "nothing to commit")

    def test_path_already_there(self):
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/metadata.json", b"{}\n")])
        self.refused(self.run_commit(), "already in")

    def test_wrong_blob(self):
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/files/documents/a.htm", b"x")])
        blob = json.load(open(f"{self.out}/tx.documents.json"))["files"][0]["blob"]
        open(f"{self.out}/blobs/{blob}", "wb").write(b"changed")
        self.refused(self.run_commit(), "sha256 or size")

    def test_run_from_another_commit(self):
        st = json.load(open(f"{self.out}/tx.stats.json")); st["repo_commit"] = "0" * 40
        json.dump(st, open(f"{self.out}/tx.stats.json", "w"))
        self.refused(self.run_commit(), "read the repo at")

    def test_checks_from_another_run(self):
        """Review #480, 1: a checks.json left by an earlier run (build.py crashed before writing a new one)
        isn't this run's: other builder, or another number of lines."""
        c = json.load(open(f"{self.out}/tx.checks.json")); c["made_by"] = ["govbot substance builder old"]
        json.dump(c, open(f"{self.out}/tx.checks.json", "w"))
        self.refused(self.run_commit(), "not from this run")
        c["made_by"] = ["govbot substance builder abc"]; c["lines"] = 5
        json.dump(c, open(f"{self.out}/tx.checks.json", "w"))
        self.refused(self.run_commit(), "not from this run")

    def test_local_changes_in_made_by(self):
        c = json.load(open(f"{self.out}/tx.checks.json")); c["made_by"] = ["govbot substance builder abc +local changes"]
        json.dump(c, open(f"{self.out}/tx.checks.json", "w"))
        self.refused(self.run_commit(), "without local changes")

    def test_original_not_as_the_line_says(self):
        self.make_out(("HB1", "HB2"), branch="main", sha="0" * 64)
        self.refused(self.run_commit(), "isn't what a line says")

    # The lean layout: lean.py, then commit.py with the originals on files.
    def test_lean_then_substance(self):
        r = self.run_lean()
        self.assertEqual(r.returncode, 0, r.stderr)
        moved = {p for p in self.tree(self.head) if "/files/" in p}
        self.assertEqual(len(moved), 4)
        self.assertEqual(self.tree("lean-files"), moved)  # exactly the files/, nothing else
        self.assertEqual(self.tree("lean-main"), self.tree(self.head) - moved)
        for b in ("lean-files", "lean-main"):
            self.assertEqual(git(self.repo, "rev-parse", f"{b}^"), self.head)
        self.assertEqual(git(self.repo, "rev-parse", "main"), self.head)
        self.refused(self.run_lean(), "already exists")
        self.refused(self.run_lean("files", "x"), "must be new local ones")

        doc = f"{BILLS}/HB1/files/documents/a.htm"
        self.make_out(("HB1", "HB2"), docs=[(doc, b"<html>a</html>")], branch="files")
        lean = ("--onto", "lean-main", "--files-onto", "lean-files", "--files-branch", "files-2")
        r = self.run_commit("main-2", *lean)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.tree("files-2"), moved | {doc})  # the document goes on files
        self.assertEqual(self.tree("main-2"), self.tree("lean-main") | {f"{BILLS}/{b}/substance.jsonl" for b in ("HB1", "HB2")})
        self.assertEqual(git(self.repo, "rev-parse", "main-2^"), git(self.repo, "rev-parse", "lean-main"))
        self.assertEqual(git(self.repo, "rev-parse", "files-2^"), git(self.repo, "rev-parse", "lean-files"))
        self.assertEqual(git(self.repo, "rev-parse", "main"), self.head)

    def test_lean_refusals(self):
        self.assertEqual(self.run_lean().returncode, 0)
        self.make_out(("HB1", "HB2"), branch="files")
        self.refused(self.run_commit(), "--onto <lean main>")  # lines on files, no lean commits named
        self.refused(self.run_commit("m", "--onto", "HEAD", "--files-onto", "lean-files", "--files-branch", "f"),
                     "made directly on HEAD")
        self.refused(self.run_commit("m", "--onto", "lean-main", "--files-onto", "lean-main", "--files-branch", "f"),
                     "doesn't hold exactly HEAD's files/")
        self.refused(self.run_commit("m", "--onto", "lean-files", "--files-onto", "lean-files", "--files-branch", "f"),
                     "isn't HEAD minus the bills' files/")
        self.make_out(("HB1", "HB2"), branch="main")
        self.refused(self.run_commit("m", "--onto", "lean-main"), "goes onto HEAD")  # lines on main, lean main
        self.make_out(("HB1",), branch="files"); self.make_out(("HB2",), branch="main")
        st = json.load(open(f"{self.out}/tx.stats.json")); st["bills"] = 2
        json.dump(st, open(f"{self.out}/tx.stats.json", "w"))
        c = json.load(open(f"{self.out}/tx.checks.json")); c["files"] = 2
        json.dump(c, open(f"{self.out}/tx.checks.json", "w"))
        self.refused(self.run_commit(), "more than one branch")

    # The originals' README (lean.py --readme-onto).
    def test_readme_is_tx_892s(self):
        """lean.py writes, for tx-892, exactly this README (blob 8cf6b8d1): the reviewed pilot commit ac1c266f's (blob
        923388e5) with its paragraph and fetch lines changed for refs/govbot/files (blob 9454fbc4), then its words
        on what is kept made true (the files listed as versions; other linked documents not saved yet, except under
        files/documents/; no "byte for byte" or "bytes as received", which old saves don't all meet)."""
        sys.path.insert(0, HERE)
        import lean
        body = lean.files_readme("Texas legislature: 89th Legislature, 2nd Called Session (2025) (892)",
                                 "govbot-archive/tx-892", "country:us/state:tx/sessions/892/bills", True,
                                 moved_from_main=True)
        self.assertEqual(hashlib.sha1(b"blob %d\0" % len(body) + body).hexdigest(), "8cf6b8d165443bad3e3efd6ac6c45eff0d6fa8bb")

    def test_readme_on_the_files_side(self):
        self.assertEqual(self.run_lean().returncode, 0)
        msg = git(self.repo, "log", "-1", "--format=%B", "lean-files")
        self.assertIn("(the files listed as the bills' versions, as the jurisdiction sent them, and their *_extracted.txt)",
                      msg)  # no documents here
        self.refused(self.run_readme("lean-files", "r0"), "give --github")  # no origin remote here
        r = self.run_readme("lean-files", "r1", "--github", "example-org/tx-892")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.tree("r1"), self.tree("lean-files") | {"README.md"})
        text = git(self.repo, "show", "r1:README.md")
        self.assertTrue(text.startswith("# Made-up legislature: a session (892): originals\n"), text[:80])
        self.assertIn(f"`{BILLS}/{{bill id}}/files/`", text)
        self.assertIn("https://raw.githubusercontent.com/example-org/tx-892/refs/govbot/files/{path}", text)
        self.assertIn("https://raw.githubusercontent.com/example-org/tx-892/{commit}/{path}", text)
        self.assertIn("git ls-remote https://github.com/example-org/tx-892 refs/govbot/files", text)
        self.assertIn("git fetch --depth 1 origin refs/govbot/files:refs/govbot/files", text)
        self.assertNotIn("files/documents/", text)  # no documents on this files side: no line about them
        self.assertIn("before they moved here", text)  # the lean clone's originals were on main
        sys.path.insert(0, HERE)
        import lean as lean_py
        fresh = lean_py.files_readme("T", "o/r", BILLS, False).decode()
        self.assertNotIn("before they moved here", fresh)  # a fresh repo's never were
        self.assertIn("at the paths of their bills' folders on `main`", fresh)
        self.assertIn("the files the jurisdiction's site lists as versions of this session's\nbills (mostly bill texts;", fresh)
        self.assertIn("Other documents a bill only links to aren't saved yet.\n", fresh)  # none fetched: no exception
        self.assertNotIn("byte for byte", fresh)
        self.assertNotIn("bytes as received", fresh)
        self.assertTrue(fresh.startswith("# T: originals\n\n**Originals only. For the data, use `main`.**\n"), fresh[:80])
        self.assertNotIn("state", fresh.replace("state:", ""))  # jurisdiction, not state (paths aside)
        self.refused(self.run_readme("r1", "r2", "--github", "example-org/tx-892"), "already has a README")
        self.refused(self.run_readme("lean-main", "r3", "--github", "example-org/tx-892"), "not a files side")
        self.refused(self.run_readme("lean-files", "files", "--github", "example-org/tx-892"), "new local --readme-branch")
        # with documents, the line about them is there
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/files/documents/a.htm", b"<html>a</html>")], branch="files")
        lean = ("--onto", "lean-main", "--files-onto", "lean-files", "--files-branch", "files-2")
        self.assertEqual(self.run_commit("main-2", *lean).returncode, 0)
        r = self.run_readme("files-2", "r4", "--github", "example-org/tx-892")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("- `files/documents/`: documents", git(self.repo, "show", "r4:README.md"))
        self.assertIn("aren't saved yet, except the ones Govbot fetched later, under `files/documents/`",
                      git(self.repo, "show", "r4:README.md"))

    def test_move_message_names_fetched_documents(self):
        """The move message names the documents Govbot fetched later only when it moves some (none: test above)."""
        os.makedirs(f"{self.repo}/{BILLS}/HB1/files/documents")
        open(f"{self.repo}/{BILLS}/HB1/files/documents/a.htm", "wb").write(b"<html>a</html>")
        git(self.repo, "add", "-A")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-q", "-m", "a document")
        r = self.run_lean()
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn(f"{BILLS}/HB1/files/documents/a.htm", self.tree("lean-files"))
        self.assertIn("(the files listed as the bills' versions, as the jurisdiction sent them, the documents Govbot "
                      "fetched later under files/documents/, and their *_extracted.txt)",
                      git(self.repo, "log", "-1", "--format=%B", "lean-files"))

    def test_uncommitted_change_in_session(self):
        open(f"{self.repo}/{BILLS}/HB1/metadata.json", "a").write(" ")
        self.refused(self.run_commit(), "uncommitted changes")


if __name__ == "__main__":
    unittest.main()
