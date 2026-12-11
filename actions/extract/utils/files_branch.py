"""The data repo's `files` branch, seen from govbot extract's run without downloading its originals.

Fresh repos (briefs/fresh-repos.md): `main` holds the data and each bill's substance.jsonl, and never an original;
`files` holds the originals (the documents as the state sent them, and their *_extracted.txt) at the paths main
used to have them, `.../bills/<bill>/files/`, and is never merged into main.

A runner can't hold every original (MA's are 27.5 GB on a ~14 GB disk), so extract keeps a *view* of `files`: a
bare repo beside the checkout with the branch's newest commit, all its folders and file names, and none of the
files' bytes (--filter=blob:none, a few MB). When extract handles a bill, that bill's own files are fetched (one
request) into a scratch folder, extract works on them there exactly as it worked in files/ on main, and what it
adds is recorded, then committed on top of the branch with a temporary index. Nothing else is downloaded, and
nothing on `files` is ever deleted.

Pushing: `files` before main, always (scripts/save.sh), so main never points at an original that isn't on the
server. Only one extract runs per repo (the workflow's concurrency group), so a rejected `files` push means
someone else wrote it: our files are re-applied on the new tip when none of their paths changed there, and
otherwise nothing is pushed and the paths are named.

    python files_branch.py layout --workspace <checkout>          prints two_branch or old_layout, or refuses
    python files_branch.py push --git-dir <view>                  pushes the view's files branch
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Dict, List, Optional, Tuple

BRANCH = "files"
LOCAL = "refs/heads/files"  # in the view: the branch with our commits
SERVER = "refs/remotes/origin/files"  # in the view: the server's tip when last fetched
FETCH_BATCH = 2000  # blobs per request (GitHub refuses one request for tens of thousands)
ORIGINAL_RE = re.compile(r"^country:us/state:[^/]+/sessions/[^/]+/bills/[^/]+/files/")
AUTHOR = {"GIT_AUTHOR_NAME": "GitHub Action", "GIT_AUTHOR_EMAIL": "action@github.com",
          "GIT_COMMITTER_NAME": "GitHub Action", "GIT_COMMITTER_EMAIL": "action@github.com"}


class Refused(Exception):
    """Extract stops: nothing more is written or pushed, and the message says why."""


def git(*args, cwd=None, git_dir=None, input=None, env=None, text=True, check=True):
    cmd = ["git"] + (["--git-dir", str(git_dir)] if git_dir else []) + list(args)
    r = subprocess.run(cmd, cwd=cwd, input=input, capture_output=True, text=text,
                       env={**os.environ, **(env or {})})
    if check and r.returncode:
        err = r.stderr if text else r.stderr.decode(errors="replace")
        raise RuntimeError(f"git {' '.join(map(str, args))}: {err.strip()}")
    return r


def layout(workspace: Path) -> str:
    """Which layout the data repo checked out at `workspace` has:
    - "two_branch": the server has a `files` branch, or the repo is new (no originals anywhere yet);
    - "old_layout": no `files` branch and the originals are on main (a repo not moved yet): extract as before.
    Refuses when main's substance.jsonl points at a `files` branch the server doesn't have: originals never go
    back on main."""
    has_files = git("ls-remote", "--heads", "origin", f"refs/heads/{BRANCH}", cwd=workspace).stdout.strip()
    if has_files:
        return "two_branch"
    names = git("ls-tree", "-r", "--name-only", "-z", "HEAD", cwd=workspace).stdout.split("\0")
    if any(ORIGINAL_RE.match(n) for n in names):
        return "old_layout"
    pointing = git("grep", "-l", "-F", '"branch": "files"', "HEAD", "--", "*substance.jsonl",
                   cwd=workspace, check=False)
    if pointing.returncode == 0:
        first = pointing.stdout.split("\n", 1)[0].split(":", 1)[-1]
        raise Refused(f"main's substance.jsonl points at originals on a `files` branch the server doesn't have "
                      f"(e.g. {first}). Extract stops rather than put originals on main; the files branch has to "
                      f"come back first.")
    return "two_branch"


class FilesView:
    """A blobless view of the `files` branch (see the module's notes)."""

    def __init__(self, git_dir: Path):
        self.git_dir = Path(git_dir)
        self.base: Optional[str] = None  # the server's tip we built on
        self.entries: Dict[str, Tuple[str, str]] = {}  # path -> (mode, blob id) at our tip
        self.pending: Dict[str, str] = {}  # path -> blob id, recorded and not yet committed

    def g(self, *args, **kw):
        return git(*args, git_dir=self.git_dir, **kw)

    @classmethod
    def open(cls, git_dir: Path, url: str, workspace: Optional[Path] = None) -> "FilesView":
        """Make (or reuse) the view at git_dir and fetch the server's tip of `files`, without its files' bytes.
        The checkout's credentials (actions/checkout's http.<url>.extraheader) are copied, never a token."""
        v = cls(git_dir)
        if not (v.git_dir / "HEAD").exists():
            git("init", "-q", "--bare", str(v.git_dir))
            v.g("remote", "add", "origin", url)
            v.g("config", "remote.origin.promisor", "true")
            v.g("config", "remote.origin.partialclonefilter", "blob:none")
            v.g("config", "gc.auto", "0")
            if workspace:
                got = git("config", "--get-regexp", r"^http\..*extraheader$", cwd=workspace, check=False).stdout
                for row in got.splitlines():
                    key, _, value = row.partition(" ")
                    v.g("config", key, value)
        v.fetch_tip(reset_local=True)
        return v

    def fetch_tip(self, reset_local=False) -> Optional[str]:
        """The server's tip of `files` (None when the branch doesn't exist yet), its folders and names only."""
        heads = self.g("ls-remote", "--heads", "origin", f"refs/heads/{BRANCH}").stdout.split()
        if heads:
            self.g("fetch", "-q", "--depth", "1", "--filter=blob:none", "--no-tags", "origin",
                   f"+refs/heads/{BRANCH}:{SERVER}")
            server = self.g("rev-parse", SERVER).stdout.strip()
        else:
            server = None
        if reset_local:
            self.base = server
            if server:
                self.g("update-ref", LOCAL, server)
            self.entries = self.tree(server) if server else {}
        return server

    @property
    def tip(self) -> Optional[str]:
        r = self.g("rev-parse", "--verify", "--quiet", LOCAL, check=False)
        return r.stdout.strip() or None

    def tree(self, rev) -> Dict[str, Tuple[str, str]]:
        out = {}
        for row in self.g("ls-tree", "-r", "-z", rev).stdout.split("\0"):
            if row:
                meta, path = row.split("\t", 1)
                mode, _, oid = meta.split()
                out[path] = (mode, oid)
        return out

    def local_blobs(self, oids) -> set:
        """Which of these blobs the view holds (never fetches one: a check on the object store only)."""
        want = set(oids)
        if not want:
            return set()
        r = self.g("cat-file", "--batch-check=%(objectname)", "--batch-all-objects")
        return want & set(r.stdout.split())

    def materialize(self, bill_rel: str, root: Path) -> Path:
        """The bill's files/ as on `files` (plus what's recorded and not committed), written under root at the
        same relative path; only this bill's blobs are fetched. Returns the folder (made even when empty)."""
        prefix = f"{bill_rel}/files/"
        mine = {p: oid for p, (_, oid) in self.entries.items() if p.startswith(prefix)}
        mine.update({p: oid for p, oid in self.pending.items() if p.startswith(prefix)})
        missing = sorted(set(mine.values()) - self.local_blobs(mine.values()))
        for i in range(0, len(missing), FETCH_BATCH):
            self.g("-c", "fetch.negotiationAlgorithm=noop", "fetch", "-q", "origin", "--no-tags",
                   "--no-write-fetch-head", "--recurse-submodules=no", "--filter=blob:none", "--stdin",
                   input="\n".join(missing[i:i + FETCH_BATCH]) + "\n")
        folder = Path(root) / bill_rel / "files"
        folder.mkdir(parents=True, exist_ok=True)
        if mine:
            paths = sorted(mine)
            out = self.g("cat-file", "--batch", input="".join(mine[p] + "\n" for p in paths).encode(), text=False).stdout
            at = 0
            for p in paths:
                header_end = out.index(b"\n", at)
                oid, kind, size = out[at:header_end].decode().split()
                if kind != "blob":
                    raise RuntimeError(f"{p}: {oid} is a {kind}, not a file")
                body = out[header_end + 1:header_end + 1 + int(size)]
                at = header_end + 1 + int(size) + 1
                rel = p[len(prefix):]
                if rel.startswith("/") or ".." in rel.split("/"):
                    raise RuntimeError(f"unsafe path on files: {p}")
                dest = folder / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(body)
        return folder

    def record(self, bill_rel: str, folder: Path) -> List[str]:
        """What extract left in the bill's scratch files/: each new or changed file is stored in the view and
        recorded for the next commit. A file on `files` that's missing here stays there (never deleted).
        Returns the recorded paths."""
        folder = Path(folder)
        found = sorted(p for p in folder.rglob("*") if p.is_file() and not p.is_symlink())
        if not found:
            return []
        oids = self.g("hash-object", "-w", "--stdin-paths", input="".join(f"{p}\n" for p in found)).stdout.split()
        changed = []
        for p, oid in zip(found, oids):
            path = f"{bill_rel}/files/{p.relative_to(folder).as_posix()}"
            if self.pending.get(path, self.entries.get(path, (None, None))[1]) != oid:
                self.pending[path] = oid
                changed.append(path)
        return changed

    def commit(self, message: str, readme: Optional[bytes] = None) -> Optional[str]:
        """One commit on top of our tip with everything recorded; None when nothing was. A branch that doesn't
        exist yet starts with `readme` (required then) and shares no history with main."""
        if not self.pending:
            return None
        tip = self.tip
        if not tip and readme is None:
            raise RuntimeError("a new files branch needs its README")
        with tempfile.TemporaryDirectory() as tmp:
            env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
            rows = [f"100644 {oid}\t{p}\n" for p, oid in sorted(self.pending.items())]
            if tip:
                self.g("read-tree", tip, env=env)
            else:
                self.g("read-tree", "--empty", env=env)
                oid = self.g("hash-object", "-w", "--stdin", input=readme, text=False).stdout.decode().strip()
                rows.append(f"100644 {oid}\tREADME.md\n")
            self.g("update-index", "--add", "--index-info", input="".join(rows), env=env)
            tree = self.g("write-tree", "--missing-ok", env=env).stdout.strip()
        commit = self.g("commit-tree", tree, *(["-p", tip] if tip else []), input=message, env=AUTHOR).stdout.strip()
        self.g("update-ref", LOCAL, commit, *([tip] if tip else []))
        self.entries = self.tree(commit)
        self.pending = {}
        return commit

    def ours(self) -> Dict[str, str]:
        """The paths our commits added or changed since the server tip we built on: path -> blob id."""
        tip = self.tip
        if not tip or tip == self.base:
            return {}
        if not self.base:
            return {p: oid for p, (_, oid) in self.tree(tip).items()}
        out = {}
        rows = self.g("diff-tree", "-r", "--no-renames", "-z", self.base, tip).stdout.split("\0")
        for meta, path in zip(rows[0::2], rows[1::2]):
            parts = meta.lstrip(":").split()
            if parts and parts[-1] in ("A", "M"):
                out[path] = parts[3]
        return out

    def push(self, attempts: int = 3) -> str:
        """Push our tip of `files`. On a moved server tip, re-apply our files on it when none of our paths
        changed there; else refuse, naming them, with nothing pushed. Returns "pushed" or "nothing"."""
        for _ in range(attempts):
            tip = self.tip
            if not tip or tip == self.base:
                return "nothing"
            r = self.g("push", "-q", "origin", f"{LOCAL}:refs/heads/{BRANCH}", check=False)
            if r.returncode == 0:
                self.base = tip
                self.g("update-ref", SERVER, tip)
                return "pushed"
            server = self.fetch_tip()
            if server == self.base:  # not a moved tip: a real failure
                raise RuntimeError(f"pushing files failed: {r.stderr.strip()}")
            if server is None:  # the branch we built on is gone: rebuilding it from our files alone would lose it
                raise Refused("the files branch extract built on is gone from the server. Nothing was pushed; "
                              "it has to come back (from govbot-history or a backup) before extract writes it.")
            self.reapply(server, tip)
        raise Refused(f"pushing files was rejected {attempts} times: someone else keeps writing it")

    def reapply(self, server: Optional[str], tip: str):
        """Our files on top of the server's new tip (no merge, so no history is needed)."""
        ours = self.ours()
        theirs = self.tree(server) if server else {}
        if self.base and server:
            rows = self.g("diff-tree", "-r", "--no-renames", "--name-only", "-z", self.base, server).stdout
            changed_there = set(filter(None, rows.split("\0")))
        else:
            changed_there = set(theirs)
        ours.pop("README.md", None) if "README.md" in theirs else None  # their README wins on a branch they made
        clash = sorted(p for p in ours if p in changed_there and theirs.get(p, (None, None))[1] != ours[p])
        if clash:
            raise Refused(f"files changed on the server while extract ran, at {len(clash)} of the same paths "
                          f"(e.g. {', '.join(clash[:3])}). Nothing was pushed; the next run starts from the new tip.")
        message = self.g("log", "-1", "--format=%B", tip).stdout
        with tempfile.TemporaryDirectory() as tmp:
            env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
            self.g("read-tree", *( [server] if server else ["--empty"]), env=env)
            self.g("update-index", "--add", "--index-info", env=env,
                   input="".join(f"100644 {oid}\t{p}\n" for p, oid in sorted(ours.items())))
            tree = self.g("write-tree", "--missing-ok", env=env).stdout.strip()
        note = f"\n(Re-applied on {server[:12]}: the branch moved while extract ran.)\n" if server else ""
        commit = self.g("commit-tree", tree, *(["-p", server] if server else []), input=message.rstrip("\n") + "\n" + note,
                        env=AUTHOR).stdout.strip()
        self.g("update-ref", LOCAL, commit)
        self.base = server
        self.entries = self.tree(commit)

    def release(self, bill_rel: str, root: Path):
        """Delete the bill's scratch folder: disk use stays at the bills being handled."""
        shutil.rmtree(Path(root) / bill_rel, ignore_errors=True)


def main(argv=None):
    import argparse
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    a = sub.add_parser("layout")
    a.add_argument("--workspace", type=Path, required=True)
    b = sub.add_parser("push")
    b.add_argument("--git-dir", type=Path, required=True)
    args = ap.parse_args(argv)
    try:
        if args.cmd == "layout":
            print(layout(args.workspace))
        else:
            v = FilesView(args.git_dir)
            v.base = v.g("rev-parse", "--verify", "--quiet", SERVER, check=False).stdout.strip() or None
            print(v.push())
    except Refused as e:
        print(f"::error::{e}", file=sys.stderr)
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
