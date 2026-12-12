#!/usr/bin/env python3
"""Offline tests for utils/files_branch.py: the blobless view of a data repo's `files` branch.

The server is a local bare repo that allows partial fetches (as GitHub does), reached over file://.

    cd actions/extract && python3 -m unittest test_files_branch
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from utils import files_branch as fb  # noqa: E402

BILLS = "country:us/state:vi/sessions/36/bills"
ENV = {"GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.org",
       "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.org"}


def git(cwd, *a, input=None):
    r = subprocess.run(["git", "-C", str(cwd), *a], capture_output=True, text=True, input=input,
                       env={**os.environ, **ENV})
    if r.returncode:
        raise RuntimeError(f"git {a}: {r.stderr}")
    return r.stdout.strip()


def write(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


class Server:
    """A data repo on a local server: main with the data, and (unless new) a files branch with two bills'
    originals."""

    def __init__(self, root: Path, with_files=True, originals_on_main=False, allow_filter=True, marker="two_branch",
                 files_at=fb.REF):
        self.root = root
        self.bare = root / "srv" / "vi.git"
        self.src = root / "src"
        git(root, "init", "-q", "-b", "main", str(self.src))
        for b in ("HB1", "HB2"):
            write(self.src / BILLS / b / "metadata.json", json.dumps({"identifier": b}))
            if originals_on_main:
                write(self.src / BILLS / b / "files" / f"{b}.pdf", f"%PDF {b}")
        write(self.src / "README.md", "# Virgin Islands: 36th Legislature\n")
        if marker:
            write(self.src / ".windycivi" / "layout", marker + "\n")
        git(self.src, "add", "-A")
        git(self.src, "commit", "-qm", "data")
        git(root, "init", "-q", "--bare", "-b", "main", str(self.bare))
        git(self.bare, "config", "uploadpack.allowFilter", "true" if allow_filter else "false")
        git(self.bare, "config", "uploadpack.allowAnySHA1InWant", "true")
        git(self.bare, "config", "receive.fsckObjects", "true")  # a malformed tree from the view is refused
        git(self.src, "push", "-q", str(self.bare), "main")
        if with_files:
            self.files = root / "files-src"
            git(root, "init", "-q", "-b", "files", str(self.files))
            write(self.files / "README.md", "# originals\n")
            for b in ("HB1", "HB2"):
                write(self.files / BILLS / b / "files" / f"{b}.pdf", f"%PDF {b} " + "x" * 5000)
                write(self.files / BILLS / b / "files" / f"{b}_extracted.txt", f"words of {b}")
            git(self.files, "add", "-A")
            git(self.files, "commit", "-qm", "originals")
            git(self.files, "push", "-q", str(self.bare), f"files:{files_at}")
        self.url = f"file://{self.bare}"

    def checkout(self):
        """The workspace a run checks out (main)."""
        ws = self.root / "ws"
        git(self.root, "clone", "-q", self.url, str(ws))
        return ws

    def files_tree(self):
        return dict(row.split("\t", 1)[::-1] for row in
                    git(self.bare, "ls-tree", "-r", "--format=%(objectname)\t%(path)", fb.REF).splitlines())


class View(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.server = Server(self.root)
        self.view = fb.FilesView.open(self.root / "view.git", self.server.url)
        self.scratch = self.root / "scratch"

    def tearDown(self):
        self.tmp.cleanup()

    def test_the_view_holds_names_but_no_bytes(self):
        self.assertEqual(len(self.view.entries), 5)  # README + 2 bills x 2
        self.assertEqual(self.view.local_blobs(oid for _, oid in self.view.entries.values()), set())

    def test_a_clone_of_the_repo_gets_none_of_the_originals(self):
        ws = self.server.checkout()  # a plain clone: every branch, no ref outside refs/heads/ and refs/tags/
        self.assertEqual(git(ws, "for-each-ref", "refs/govbot"), "")
        got = [oid for oid in self.server.files_tree().values()
               if subprocess.run(["git", "-C", str(ws), "cat-file", "-e", oid]).returncode == 0]
        self.assertEqual(got, [])

    def test_the_view_refuses_a_files_branch_not_moved_yet(self):
        git(self.server.files, "commit", "-q", "--allow-empty", "-m", "more")
        git(self.server.files, "push", "-q", str(self.server.bare), f"files:{fb.OLD_BRANCH}")
        with self.assertRaises(fb.Refused) as e:
            fb.FilesView.open(self.root / "view2.git", self.server.url)
        self.assertIn("files_ref_move.sh", str(e.exception))

    def test_the_view_takes_a_files_branch_left_at_the_refs_commit(self):
        git(self.server.bare, "update-ref", fb.OLD_BRANCH, fb.REF)
        view = fb.FilesView.open(self.root / "view2.git", self.server.url)
        self.assertEqual(view.tip, git(self.server.bare, "rev-parse", fb.REF))

    def test_a_bill_is_materialised_alone(self):
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        self.assertEqual(sorted(p.name for p in d.iterdir()), ["HB1.pdf", "HB1_extracted.txt"])
        self.assertTrue((d / "HB1.pdf").read_bytes().startswith(b"%PDF HB1 "))
        held = self.view.local_blobs(oid for _, oid in self.view.entries.values())
        hb2 = {oid for p, (_, oid) in self.view.entries.items() if "/HB2/" in p}
        self.assertEqual(len(held), 2)
        self.assertFalse(held & hb2, "another bill's originals were downloaded")

    def test_new_files_are_committed_on_the_tip_and_pushed(self):
        before = self.server.files_tree()
        main_before = git(self.server.bare, "rev-parse", "main")
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        write(d / "HB1_Engrossed.pdf", "%PDF engrossed")
        write(d / "HB1_Engrossed_extracted.txt", "engrossed words")
        self.assertEqual(self.view.record(f"{BILLS}/HB1", d),
                         [f"{BILLS}/HB1/files/HB1_Engrossed.pdf", f"{BILLS}/HB1/files/HB1_Engrossed_extracted.txt"])
        tip = self.view.tip
        c = self.view.commit("files: HB1 engrossed\n")
        self.assertEqual(git(self.view.git_dir, "rev-parse", f"{c}^"), tip)
        self.assertEqual(self.view.push(), "pushed")
        after = self.server.files_tree()
        self.assertEqual({p: o for p, o in after.items() if p in before}, before, "an original changed")
        self.assertEqual(set(after) - set(before), {f"{BILLS}/HB1/files/HB1_Engrossed.pdf",
                                                    f"{BILLS}/HB1/files/HB1_Engrossed_extracted.txt"})
        self.assertEqual(git(self.server.bare, "rev-parse", "main"), main_before)
        self.assertEqual(self.view.push(), "nothing")
        # the view downloaded HB1's two files and nothing else, through the commit and the push
        self.assertEqual(self.view.blobs_on_disk(), self.view.held)
        self.assertEqual(len(self.view.held), 4)
        self.assertFalse(self.view.held & {o for p, (_, o) in self.view.entries.items() if "/HB2/" in p or p == "README.md"})

    def test_a_folder_and_files_named_alike_make_a_valid_tree(self):
        # git orders a folder as if its name ended in "/": documents.pdf, documents/ , documents0.pdf
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        for name in ("documents/a.html", "documents.pdf", "documents-x.pdf", "documents0.pdf", "Documents.pdf"):
            write(d / name, name)
        self.view.record(f"{BILLS}/HB1", d)
        self.view.commit("files: alike\n")
        self.assertEqual(self.view.push(), "pushed")  # the server checks every object it receives
        git(self.server.bare, "fsck", "--strict", "--no-progress")
        self.assertIn(f"{BILLS}/HB1/files/documents/a.html", self.server.files_tree())

    def test_unchanged_files_record_nothing_and_nothing_is_deleted(self):
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        (d / "HB1.pdf").unlink()
        self.assertEqual(self.view.record(f"{BILLS}/HB1", d), [])
        self.assertIsNone(self.view.commit("nothing\n"))
        self.assertIn(f"{BILLS}/HB1/files/HB1.pdf", self.server.files_tree())

    def test_a_moved_tip_with_other_paths_is_built_on(self):
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        write(d / "HB1_new.pdf", "%PDF mine")
        self.view.record(f"{BILLS}/HB1", d)
        self.view.commit("files: mine\n")
        write(self.server.files / BILLS / "HB2" / "files" / "HB2_theirs.pdf", "%PDF theirs")
        git(self.server.files, "add", "-A")
        git(self.server.files, "commit", "-qm", "theirs")
        git(self.server.files, "push", "-q", str(self.server.bare), f"files:{fb.REF}")
        theirs = git(self.server.bare, "rev-parse", fb.REF)
        self.assertEqual(self.view.push(), "pushed")
        tree = self.server.files_tree()
        self.assertIn(f"{BILLS}/HB1/files/HB1_new.pdf", tree)
        self.assertIn(f"{BILLS}/HB2/files/HB2_theirs.pdf", tree)
        self.assertEqual(git(self.server.bare, "rev-parse", f"{fb.REF}^"), theirs)
        self.assertIn("Re-applied on", git(self.server.bare, "log", "-1", "--format=%B", fb.REF))
        self.assertEqual(self.view.blobs_on_disk(), self.view.held)  # their new file wasn't downloaded
        self.assertEqual(len(self.view.held), 3)

    def test_a_moved_tip_with_the_same_path_stops_and_pushes_nothing(self):
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        write(d / "HB1_new.pdf", "%PDF mine")
        self.view.record(f"{BILLS}/HB1", d)
        self.view.commit("files: mine\n")
        write(self.server.files / BILLS / "HB1" / "files" / "HB1_new.pdf", "%PDF theirs")
        git(self.server.files, "add", "-A")
        git(self.server.files, "commit", "-qm", "theirs")
        git(self.server.files, "push", "-q", str(self.server.bare), f"files:{fb.REF}")
        theirs = git(self.server.bare, "rev-parse", fb.REF)
        with self.assertRaises(fb.Refused) as e:
            self.view.push()
        self.assertIn("HB1_new.pdf", str(e.exception))
        self.assertEqual(git(self.server.bare, "rev-parse", fb.REF), theirs)

    def test_a_files_branch_gone_from_the_server_is_not_rebuilt_from_our_files(self):
        d = self.view.materialize(f"{BILLS}/HB1", self.scratch)
        write(d / "HB1_new.pdf", "%PDF mine")
        self.view.record(f"{BILLS}/HB1", d)
        self.view.commit("files: mine\n")
        git(self.server.bare, "update-ref", "-d", fb.REF)
        # a push refused for another reason (a server hook here), so the view looks again and finds no branch
        hook = self.server.bare / "hooks" / "pre-receive"
        write(hook, "#!/bin/sh\necho no >&2\nexit 1\n")
        hook.chmod(0o755)
        with self.assertRaises(fb.Refused) as e:
            self.view.push()
        self.assertIn("is gone from the server", str(e.exception))
        hook.unlink()
        self.assertEqual(git(self.server.bare, "for-each-ref", fb.REF), "")

    def test_push_from_the_command_line(self):
        d = self.view.materialize(f"{BILLS}/HB2", self.scratch)
        write(d / "HB2_new.pdf", "%PDF new")
        self.view.record(f"{BILLS}/HB2", d)
        self.view.commit("files: HB2\n")
        r = subprocess.run([sys.executable, str(Path(fb.__file__)), "push", "--git-dir", str(self.view.git_dir)],
                           capture_output=True, text=True)
        self.assertEqual((r.returncode, r.stdout.strip()), (0, "pushed"), r.stderr)
        self.assertIn(f"{BILLS}/HB2/files/HB2_new.pdf", self.server.files_tree())


class Refusals(unittest.TestCase):
    def test_a_server_without_partial_fetches_is_refused_before_any_download(self):
        with tempfile.TemporaryDirectory() as t:
            server = Server(Path(t), allow_filter=False)
            with self.assertRaises(fb.Refused) as e:
                fb.FilesView.open(Path(t) / "view.git", server.url)
            self.assertIn("doesn't offer partial fetches", str(e.exception))
            self.assertEqual(fb.FilesView(Path(t) / "view.git").blobs_on_disk(), set())

    def test_a_git_older_than_the_tested_minimum_is_refused(self):
        real = fb.git_version
        fb.git_version = lambda: (2, 30)
        try:
            with tempfile.TemporaryDirectory() as t:
                with self.assertRaises(fb.Refused) as e:
                    fb.FilesView.open(Path(t) / "view.git", "file:///nowhere")
                self.assertIn("older than 2.37", str(e.exception))
        finally:
            fb.git_version = real


class NewBranch(unittest.TestCase):
    def test_a_new_repos_first_push_makes_the_branch_with_its_readme(self):
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)
            server = Server(root, with_files=False)
            view = fb.FilesView.open(root / "view.git", server.url)
            self.assertIsNone(view.tip)
            d = view.materialize(f"{BILLS}/HB1", root / "scratch")
            self.assertEqual(list(d.iterdir()), [])
            write(d / "HB1.pdf", "%PDF first")
            view.record(f"{BILLS}/HB1", d)
            with self.assertRaises(fb.Refused):
                view.commit("files: first\n")  # a new branch needs its README
            view.commit("files: first\n", readme=b"# originals\n")
            self.assertEqual(view.push(), "pushed")
            self.assertEqual(set(server.files_tree()), {"README.md", f"{BILLS}/HB1/files/HB1.pdf"})
            self.assertEqual(git(server.bare, "rev-list", "--count", fb.REF), "1")  # no history shared with main
            shared = subprocess.run(["git", "-C", str(server.bare), "merge-base", fb.REF, "main"],
                                    capture_output=True)
            self.assertEqual(shared.returncode, 1, "files shares history with main")


class Layout(unittest.TestCase):
    """main's .windycivi/layout marker decides; no marker is the old layout, whatever main holds."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def layout(self, **server):
        self.server = Server(self.root, **server)
        return fb.layout(self.server.checkout())

    def refused(self, **server):
        with self.assertRaises(fb.Refused) as e:
            self.layout(**server)
        return str(e.exception)

    def test_a_fresh_repo_with_its_files_branch(self):
        self.assertEqual(self.layout(), "two_branch")

    def test_a_fresh_repo_before_its_first_save(self):
        self.assertEqual(self.layout(with_files=False), "two_branch")

    def test_a_repo_not_moved_yet(self):
        self.assertEqual(self.layout(with_files=False, originals_on_main=True, marker=None), "old_layout")

    def test_a_repo_with_no_originals_yet_is_not_a_fresh_repo(self):
        # va-2027, ca-20272028 ... have none on main; without the marker they stay as they are
        self.assertEqual(self.layout(with_files=False, marker=None), "old_layout")

    def test_a_files_branch_without_the_marker_stops(self):
        self.assertIn(f"the server has {fb.REF}", self.refused(marker=None))

    def test_an_unknown_marker_stops(self):
        self.assertIn("'three_branch'", self.refused(marker="three_branch"))

    def test_substance_pointing_at_a_missing_files_branch_stops(self):
        server = Server(self.root, with_files=False)
        write(server.src / BILLS / "HB1" / "substance.jsonl",
              json.dumps({"original": {"branch": "files", "path": "x"}}) + "\n")
        git(server.src, "add", "-A")
        git(server.src, "commit", "-qm", "substance")
        git(server.src, "push", "-q", str(server.bare), "main")
        with self.assertRaises(fb.Refused) as e:
            fb.layout(server.checkout())
        self.assertIn("points at originals in refs/govbot/files, which the server doesn't have", str(e.exception))

    def test_a_files_branch_not_moved_yet_stops(self):
        # made fresh before the switch: the originals still on refs/heads/files, nothing at refs/govbot/files
        self.assertIn("one-time move", self.refused(files_at=fb.OLD_BRANCH))

    def test_a_files_branch_not_moved_yet_stops_without_the_marker_too(self):
        self.assertIn("one-time move", self.refused(files_at=fb.OLD_BRANCH, marker=None))

    def test_a_files_branch_left_at_the_refs_commit_is_only_warned_about(self):
        server = Server(self.root)  # the move's last step, deleting the branch, not done yet
        git(server.bare, "update-ref", fb.OLD_BRANCH, fb.REF)
        self.assertEqual(fb.layout(server.checkout()), "two_branch")

    def test_a_files_branch_that_moved_on_from_the_ref_stops(self):
        server = Server(self.root)
        git(server.files, "commit", "-q", "--allow-empty", "-m", "written to the branch after the move")
        git(server.files, "push", "-q", str(server.bare), f"files:{fb.OLD_BRANCH}")
        with self.assertRaises(fb.Refused) as e:
            fb.layout(server.checkout())
        self.assertIn("has both a `files` branch", str(e.exception))

    def test_a_move_stopped_halfway_then_written_to_stops_and_says_how_to_finish(self):
        # the review's M1: the ref made, the branch left at its commit, then extract moved the ref on
        server = Server(self.root)
        git(server.bare, "update-ref", fb.OLD_BRANCH, fb.REF)
        git(server.files, "commit", "-q", "--allow-empty", "-m", "an extract run after the half move")
        git(server.files, "push", "-q", str(server.bare), f"files:{fb.REF}")
        with self.assertRaises(fb.Refused) as e:
            fb.layout(server.checkout())
        self.assertIn("stopped halfway", str(e.exception))
        self.assertIn("files_ref_move.sh", str(e.exception))

    def test_a_server_that_doesnt_answer(self):
        # old layout: extraction goes on as before; a fresh repo: stops (it can't tell where files are)
        for marker, want in ((None, "old_layout"), ("two_branch", fb.GitFailed)):
            with tempfile.TemporaryDirectory() as t:
                ws = Server(Path(t), with_files=False, marker=marker).checkout()
                git(ws, "remote", "set-url", "origin", f"file://{t}/gone.git")
                if want == "old_layout":
                    self.assertEqual(fb.layout(ws), "old_layout")
                else:
                    with self.assertRaises(want):
                        fb.layout(ws)



class Move(unittest.TestCase):
    """scripts/files_ref_move.sh, the one-time move, against local servers (FILES_REF_MOVE_BASE)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def move(self, *repos):
        return subprocess.run(["bash", str(Path(__file__).parent / "scripts" / "files_ref_move.sh"), *repos],
                              capture_output=True, text=True,
                              env={**os.environ, **ENV, "FILES_REF_MOVE_BASE": f"file://{self.root}/srv/"})

    def refs(self, server):
        return git(server.bare, "for-each-ref", "--format=%(objectname) %(refname)", fb.REF, fb.OLD_BRANCH)

    def test_a_branch_moves_to_the_ref_in_one_push_and_a_second_run_changes_nothing(self):
        server = Server(self.root, files_at=fb.OLD_BRANCH)
        tip = git(server.bare, "rev-parse", fb.OLD_BRANCH)
        r = self.move("vi")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.refs(server), f"{tip} {fb.REF}")
        self.assertEqual(fb.layout(server.checkout()), "two_branch")
        r = self.move("vi")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("nothing to move", r.stdout)
        self.assertEqual(self.refs(server), f"{tip} {fb.REF}")

    def test_a_move_stopped_halfway_is_finished(self):
        server = Server(self.root)
        git(server.bare, "update-ref", fb.OLD_BRANCH, fb.REF)
        r = self.move("vi")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.refs(server), f"{git(server.bare, 'rev-parse', fb.REF)} {fb.REF}")

    def test_a_move_stopped_halfway_then_written_to_is_finished(self):
        server = Server(self.root)
        git(server.bare, "update-ref", fb.OLD_BRANCH, fb.REF)
        git(server.files, "commit", "-q", "--allow-empty", "-m", "an extract run after the half move")
        git(server.files, "push", "-q", str(server.bare), f"files:{fb.REF}")
        ahead = git(server.bare, "rev-parse", fb.REF)
        r = self.move("vi")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual(self.refs(server), f"{ahead} {fb.REF}")

    def test_a_branch_with_commits_the_ref_lacks_is_left_for_a_person(self):
        server = Server(self.root)
        git(server.files, "commit", "-q", "--allow-empty", "-m", "written to the branch, not the ref")
        git(server.files, "push", "-q", str(server.bare), f"files:{fb.OLD_BRANCH}")
        before = self.refs(server)
        r = self.move("vi")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("has commits refs/govbot/files", r.stdout)
        self.assertEqual(self.refs(server), before)

    def test_it_stops_at_the_first_repo_that_fails(self):
        server = Server(self.root, files_at=fb.OLD_BRANCH)
        before = self.refs(server)
        r = self.move("nope", "vi")
        self.assertEqual(r.returncode, 1, r.stdout + r.stderr)
        self.assertIn("Stopped at nope", r.stdout)
        self.assertEqual(self.refs(server), before)

if __name__ == "__main__":
    unittest.main()
