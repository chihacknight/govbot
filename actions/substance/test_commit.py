#!/usr/bin/env python3
"""Offline tests for commit.py, on a tiny made-up data repo (TX's session folder, two bills).

    cd actions/substance && python3 test_commit.py
"""
import hashlib, json, os, shutil, subprocess, sys, tempfile, unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SESS = json.load(open(f"{HERE}/states.json"))["tx"]["session"]
BILLS = f"country:us/state:tx/sessions/{SESS}/bills"


def git(repo, *a):
    return subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True, check=True).stdout.strip()


class Commit(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = self.tmp.name
        self.repo, self.out = f"{t}/repo", f"{t}/out"
        for b in ("HB1", "HB2"):
            os.makedirs(f"{self.repo}/{BILLS}/{b}")
            open(f"{self.repo}/{BILLS}/{b}/metadata.json", "w").write("{}\n")
        git(t, "init", "-q", "-b", "main", self.repo)
        git(self.repo, "add", "-A")
        git(self.repo, "-c", "user.name=t", "-c", "user.email=t@example.org", "commit", "-q", "-m", "seed")
        self.head = git(self.repo, "rev-parse", "HEAD")
        self.make_out(("HB1", "HB2"))

    def tearDown(self):
        self.tmp.cleanup()

    def make_out(self, bills, docs=()):
        for b in bills:
            os.makedirs(f"{self.out}/tx/{SESS}/{b}", exist_ok=True)
            open(f"{self.out}/tx/{SESS}/{b}/substance.jsonl", "w").write(json.dumps({"bill": b}) + "\n")
        json.dump({"bills": len(bills), "limit": None, "repo_commit": self.head, "repo_changes": 0},
                  open(f"{self.out}/tx.stats.json", "w"))
        json.dump({"ok": True, "files": len(bills), "originals": {"rehash": "all"},
                   "made_by": ["govbot substance builder abc"]}, open(f"{self.out}/tx.checks.json", "w"))
        if docs:
            os.makedirs(f"{self.out}/blobs", exist_ok=True)
            files = []
            for path, data in docs:
                sha = hashlib.sha256(data).hexdigest()
                open(f"{self.out}/blobs/{sha}", "wb").write(data)
                files.append({"path": path, "blob": sha, "bytes": len(data)})
            json.dump({"blobs": f"{self.out}/blobs", "files": files}, open(f"{self.out}/tx.documents.json", "w"))

    def run_commit(self, branch="substance-pilot"):
        return subprocess.run([sys.executable, "-I", f"{HERE}/commit.py", "tx", "--repo", self.repo, "--out", self.out,
                               "--branch", branch], capture_output=True, text=True)

    def refused(self, r, why):
        self.assertNotEqual(r.returncode, 0, r.stdout)
        self.assertIn(why, r.stderr)
        self.assertEqual(git(self.repo, "rev-parse", "main"), self.head)

    def test_adds_only(self):
        self.make_out(("HB1", "HB2"), docs=[(f"{BILLS}/HB1/files/documents/a.htm", b"<html>a</html>")])
        r = self.run_commit()
        self.assertEqual(r.returncode, 0, r.stderr)
        new = json.loads(r.stdout)["commit"]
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

    def test_local_changes_in_made_by(self):
        c = json.load(open(f"{self.out}/tx.checks.json")); c["made_by"] = ["govbot substance builder abc +local changes"]
        json.dump(c, open(f"{self.out}/tx.checks.json", "w"))
        self.refused(self.run_commit(), "without local changes")

    def test_uncommitted_change_in_session(self):
        open(f"{self.repo}/{BILLS}/HB1/metadata.json", "a").write(" ")
        self.refused(self.run_commit(), "uncommitted changes")


if __name__ == "__main__":
    unittest.main()
