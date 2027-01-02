"""The data repo's originals under `refs/govbot/files`, seen from govbot extract's run without downloading them.

Fresh repos: `main` holds the data and each bill's substance.jsonl, and never an original; the ref
`refs/govbot/files` ("files" in substance.jsonl's `original.branch`) holds the originals (the documents as the
state sent them, and their *_extracted.txt) at the paths main used to have them, `.../bills/<bill>/files/`, and is
never merged into main. It is a ref outside refs/heads/ and refs/tags/, so a clone, a `git fetch` of the branches
and actions/checkout's `fetch-depth: 0` never download it: only a fetch that names it does. A repo that still
keeps them on a `files` branch (refs/heads/files, before the switch) is refused until the one-time move
(actions/extract/docs/files-ref-move.md).

A runner can't hold every original (MA's are 27.5 GB on a ~14 GB disk), so extract keeps a *view* of `files`: a
bare repo beside the checkout with the branch's newest commit, all its folders and file names, and none of the
files' bytes (--filter=blob:none, a few MB). When extract handles a bill, that bill's own files are fetched (one
request) into a scratch folder, extract works on them there exactly as it worked in files/ on main, and what it
adds is recorded, then committed on top of the branch with a temporary index. Nothing else is downloaded, and
nothing on `files` is ever deleted.

No command may download a file the run didn't ask for: every command on the view runs with GIT_NO_LAZY_FETCH=1
(git 2.44+), and commits are built from trees alone (tree objects written directly), because before 2.44 nothing stops a
promisor repo from fetching every missing blob it looks at (git 2.37's read-tree on the tip fetched the whole
branch: MA's 27.5 GB). After each commit and push the view's blobs are counted against the ones it asked for.

Pushing: `files` before main, always (scripts/save.sh), so main never points at an original that isn't on the
server. Only one extract runs per repo (the workflow's concurrency group), so a rejected `files` push means
someone else wrote it: our files are re-applied on the new tip when none of their paths changed there, and
otherwise nothing is pushed and the paths are named.

    python files_branch.py layout --workspace <checkout>          prints two_branch or old_layout, or refuses
    python files_branch.py push --git-dir <view>                  pushes the view's files to refs/govbot/files
"""
import collections
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Callable, Dict, List, Optional, Tuple

try:
    from . import too_big
except ImportError:  # run as a script (save.sh's `files_branch.py push`)
    import too_big

REF = "refs/govbot/files"  # on the server: the originals (not a branch, so no clone downloads them)
OLD_BRANCH = "refs/heads/files"  # on the server: where they were before the switch to REF
LOCAL = "refs/heads/files"  # in the view: our commits
SERVER = "refs/remotes/origin/files"  # in the view: the server's tip of REF when last fetched
FETCH_BATCH = 2000  # blobs per request (GitHub refuses one request for tens of thousands)
MIN_GIT = (2, 37)  # the oldest git these tests ran on (2.37.1; also 2.50.1); GitHub's runners have newer
NO_LAZY = {"GIT_NO_LAZY_FETCH": "1"}
AUTHOR = {"GIT_AUTHOR_NAME": "GitHub Action", "GIT_AUTHOR_EMAIL": "action@github.com",
          "GIT_COMMITTER_NAME": "GitHub Action", "GIT_COMMITTER_EMAIL": "action@github.com"}


class Refused(Exception):
    """Extract stops: nothing more is written or pushed, and the message says why."""


class GitFailed(RuntimeError):
    """A git command on the view failed (a fetch, a push): extract stops rather than go on without `files`."""


def git(*args, cwd=None, git_dir=None, input=None, env=None, text=True, check=True):
    cmd = ["git"] + (["--git-dir", str(git_dir)] if git_dir else []) + list(args)
    r = subprocess.run(cmd, cwd=cwd, input=input, capture_output=True, text=text,
                       env={**os.environ, **(env or {})})
    if check and r.returncode:
        err = r.stderr if text else r.stderr.decode(errors="replace")
        raise GitFailed(f"git {' '.join(map(str, args))}: {err.strip()}")
    return r


MARKER = ".windycivi/layout"  # on main; "two_branch" in a fresh repo (written by seed and the fresh-repo tool)


def layout(workspace: Path) -> str:
    """Which layout the data repo checked out at `workspace` has, from main's marker (MARKER):
    - "two_branch": the marker says so (the repo was made fresh: seeded, or moved by the fresh-repo tool). Its
      REF may not exist yet (a new repo: extract's first save makes it), unless main's substance.jsonl already
      points at it: then it refuses, since originals never go back on main.
    - "old_layout": no marker (every repo not made fresh, whether or not it has originals on main yet):
      the action refuses it (the layout is retired, 2027-01-01). Refuses when the server has REF or main's
      substance.jsonl points at it anyway: something made the repo two-branch without its marker.
    Either way it refuses while the server has a `files` branch (OLD_BRANCH) that REF doesn't match, naming
    the command that moves it (scripts/files_ref_move.sh): not moved yet, or a move that stopped halfway after
    which extract wrote to REF. A branch at REF's own commit (stopped halfway, nothing written since) is only
    warned about.
    A layout is never guessed from what main holds: a repo with no originals yet isn't a fresh repo."""
    marker_file = Path(workspace) / MARKER
    marker = marker_file.read_text(encoding="utf-8").strip() if marker_file.exists() else None
    if marker not in (None, "two_branch"):
        raise Refused(f"{MARKER} says {marker!r}; the layouts extract knows are two_branch, or none (old layout)")
    pointing = git("grep", "-l", "-F", '"branch": "files"', "HEAD", "--", "*substance.jsonl",
                   cwd=workspace, check=False)
    points = pointing.stdout.split("\n", 1)[0].split(":", 1)[-1] if pointing.returncode == 0 else None
    try:
        refs = server_refs(cwd=workspace)
    except GitFailed as e:
        if marker is None and not points:  # an old-layout repo: don't let a passing network failure stop it
            print(f"::warning::couldn't ask the server for {REF} ({e}); no {MARKER}, so the old layout",
                  file=sys.stderr)
            return "old_layout"
        raise
    has_files = REF in refs
    if OLD_BRANCH in refs:
        if refs[OLD_BRANCH] != refs.get(REF):
            raise Refused(not_moved(refs, cwd=workspace))
        print(f"::warning::the `files` branch is still on the server, at {REF}'s commit: the move stopped before "
              f"deleting it. {move_command(cwd=workspace)} finishes it.", file=sys.stderr)
    if marker == "two_branch":
        if points and not has_files:
            raise Refused(f"main's substance.jsonl points at originals in {REF}, which the server doesn't have "
                          f"(e.g. {points}). Extract stops rather than put originals on main; {REF} has to come "
                          f"back first.")
        return "two_branch"
    if has_files or points:
        raise Refused(f"main has no {MARKER} marker, but " + (f"the server has {REF}" if has_files else
                      f"its substance.jsonl points at {REF} (e.g. {points})") + ": the repo was made "
                      f"two-branch without its marker. Extract stops rather than put originals on main; add the "
                      f"marker (two_branch) to main if the repo is fresh.")
    return "old_layout"


def move_command(cwd=None, git_dir=None) -> str:
    """The command that moves (or finishes moving) this repo's originals to REF."""
    url = git("remote", "get-url", "origin", cwd=cwd, git_dir=git_dir, check=False).stdout.strip()
    repo = re.sub(r"\.git$", "", re.sub(r"^.*github\.com[:/]", "", url)) if "github.com" in url else "<org/repo>"
    return f"`bash actions/extract/scripts/files_ref_move.sh {repo}` (actions/extract/docs/files-ref-move.md)"


def not_moved(refs: Dict[str, str], cwd=None, git_dir=None) -> str:
    """Why extract stops on a server whose `files` branch REF doesn't match, and what finishes the move."""
    branch, ref = refs[OLD_BRANCH][:12], refs.get(REF, "")[:12]
    if not ref:
        why = f"the server keeps the originals on a `files` branch ({branch}), not at {REF}: the one-time move"
    else:
        why = (f"the server has both a `files` branch ({branch}) and {REF} ({ref}): a move that stopped halfway, "
               f"and extract wrote to {REF} since? The move's script deletes the branch when {REF} holds all of "
               f"it, and otherwise stops for a person to look")
    return f"{why}. Extract stops; nothing was written. Run {move_command(cwd=cwd, git_dir=git_dir)}."


def server_refs(cwd=None, git_dir=None) -> Dict[str, str]:
    """REF and OLD_BRANCH as the server has them: ref -> commit, for those that exist."""
    out = git("ls-remote", "origin", REF, OLD_BRANCH, cwd=cwd, git_dir=git_dir).stdout
    return {ref: oid for oid, ref in (row.split("\t") for row in out.splitlines() if row)}


def git_version() -> Tuple[int, ...]:
    m = re.search(r"(\d+)\.(\d+)", git_version_text())
    return tuple(map(int, m.groups())) if m else (0, 0)


def git_version_text() -> str:
    return git("--version").stdout.strip().replace("git version ", "")


class FilesView:
    """A blobless view of the server's REF (see the module's notes)."""

    def __init__(self, git_dir: Path):
        self.git_dir = Path(git_dir)
        self.base: Optional[str] = None  # the server's tip we built on
        self.entries: Dict[str, Tuple[str, str]] = {}  # path -> (mode, blob id) at our tip
        self.pending: Dict[str, str] = {}  # path -> blob id, recorded and not yet committed

        self.held: Optional[set] = None  # the blobs the view holds: listed once, then kept up to date

    def g(self, *args, env=None, **kw):
        return git(*args, git_dir=self.git_dir, env={**NO_LAZY, **(env or {})}, **kw)

    def blobs_on_disk(self) -> set:
        """Every blob in the view's object store (a full listing: once per open, commit and push, not per bill)."""
        out = self.g("cat-file", "--batch-check=%(objecttype) %(objectname)", "--batch-all-objects").stdout.split("\n")
        return {row.split()[1] for row in out if row.startswith("blob ")}

    def no_unasked_blobs(self, step: str):
        extra = self.blobs_on_disk() - (self.held or set())
        if extra:
            raise Refused(f"the files view holds {len(extra)} file(s) nobody asked for after {step} (git "
                          f"{git_version_text()}): extract stops before downloading the whole branch fills the disk")

    @classmethod
    def open(cls, git_dir: Path, url: str, workspace: Optional[Path] = None) -> "FilesView":
        """Make (or reuse) the view at git_dir and fetch the server's tip of REF, without its files' bytes.
        The checkout's auth header (actions/checkout's http.<url>.extraheader, which carries the job's
        GITHUB_TOKEN) is copied into the view's config, which lives outside the checkout; nothing else is.
        Refuses a git older than MIN_GIT, and a server that doesn't offer partial fetches (it would send every
        file's bytes)."""
        if git_version() < MIN_GIT:
            raise Refused(f"git {git_version_text()} is older than {'.'.join(map(str, MIN_GIT))}, the oldest the "
                          "files view was tested on")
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
        v.held = v.blobs_on_disk()  # a view reused by a later run keeps what it fetched
        if not v.offers_filter():
            raise Refused(f"the server doesn't offer partial fetches (uploadpack.allowFilter): fetching {REF} "
                          "would download every original")
        v.fetch_tip(reset_local=True)
        v.no_unasked_blobs("the first fetch")
        return v

    def offers_filter(self) -> bool:
        """The server says it can filter a fetch (protocol v2 'fetch=... filter', or v0's 'filter' capability)."""
        r = self.g("ls-remote", "origin", REF, env={"GIT_TRACE_PACKET": "1"})
        return any(re.search(r"(fetch=.*\bfilter\b|\0.*\bfilter\b|< filter$)", row) for row in r.stderr.splitlines())

    def fetch_tip(self, reset_local=False) -> Optional[str]:
        """The server's tip of REF (None when it doesn't exist yet), its folders and names only."""
        refs = server_refs(git_dir=self.git_dir)
        if OLD_BRANCH in refs and refs[OLD_BRANCH] != refs.get(REF):
            raise Refused(not_moved(refs, git_dir=self.git_dir))
        if REF in refs:
            self.g("fetch", "-q", "--depth", "1", "--filter=blob:none", "--no-tags", "origin", f"+{REF}:{SERVER}")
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
        """Which of these blobs the view holds (never fetches one: from the set kept since open)."""
        if self.held is None:
            self.held = self.blobs_on_disk()
        return set(oids) & self.held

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
            self.held.update(missing[i:i + FETCH_BATCH])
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
                    raise Refused(f"{p}: {oid} is a {kind}, not a file")
                body = out[header_end + 1:header_end + 1 + int(size)]
                at = header_end + 1 + int(size) + 1
                rel = p[len(prefix):]
                if rel.startswith("/") or ".." in rel.split("/"):
                    raise Refused(f"unsafe path on files: {p}")
                dest = folder / rel
                dest.parent.mkdir(parents=True, exist_ok=True)
                dest.write_bytes(body)
        return folder

    def record(self, bill_rel: str, folder: Path,
               on_too_big: Optional[Callable[[str, Path, int], None]] = None) -> List[str]:
        """What extract left in the bill's scratch files/: each new or changed file is stored in the view and
        recorded for the next commit. A file on `files` that's missing here stays there (never deleted).
        The guard: a new or changed file over too_big.LIMIT is never recorded (GitHub refuses a push with a file
        of 100 MiB or more, and main waits for `files`): the log has an ::error:: naming it, on_too_big(path, file,
        bytes) is called, and the rest of the bill is recorded. on_too_big keeps a copy on the repo's release and
        lists it; extract's also moves the file out of the scratch folder (too_big.SPOOL), so the builder never
        points at it. One already on `files` unchanged is left as it is. Returns the recorded paths."""
        folder = Path(folder)
        found = sorted(p for p in folder.rglob("*") if p.is_file() and not p.is_symlink())
        for p in [p for p in found if p.stat().st_size > too_big.LIMIT]:
            path = f"{bill_rel}/files/{p.relative_to(folder).as_posix()}"
            oid = self.g("hash-object", str(p)).stdout.strip()  # not written to the view
            if self.pending.get(path, self.entries.get(path, (None, None))[1]) == oid:
                continue  # already on files (or recorded), unchanged
            found.remove(p)
            size = p.stat().st_size
            print(f"::error::{path} is {size} bytes, over the {too_big.LIMIT}-byte limit for refs/govbot/files "
                  f"(GitHub refuses files of 100 MiB or more): not recorded, so the save isn't blocked"
                  + (f"; a copy goes on the repo's release, listed in {too_big.LIST}" if on_too_big else ""), file=sys.stderr)
            if on_too_big:
                on_too_big(path, p, size)
        if not found:
            return []
        oids = self.g("hash-object", "-w", "--stdin-paths", input="".join(f"{p}\n" for p in found)).stdout.split()
        self.held.update(oids)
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
            raise Refused(f"a new {REF} needs its README")
        changes = dict(self.pending)
        if not tip:
            oid = self.g("hash-object", "-w", "--stdin", input=readme, text=False).stdout.decode().strip()
            self.held.add(oid)
            changes["README.md"] = oid
        tree = self.build_tree(f"{tip}^{{tree}}" if tip else None, changes)
        commit = self.g("commit-tree", tree, *(["-p", tip] if tip else []), input=message, env=AUTHOR).stdout.strip()
        self.g("update-ref", LOCAL, commit, *([tip] if tip else []))
        self.entries = self.tree(commit)
        self.pending = {}
        self.no_unasked_blobs("a commit")
        return commit

    def build_tree(self, base: Optional[str], changes: Dict[str, str]) -> str:
        """The tree `base` with these files (path -> blob id) added or replaced, made from trees alone: only the
        folders on the changed paths are written, every other subtree is reused by id, and no blob is looked at,
        so nothing is fetched whatever git's version."""
        entries = {}  # name -> (mode, type, id)
        if base:
            for row in self.g("ls-tree", "-z", base).stdout.split("\0"):
                if row:
                    meta, name = row.split("\t", 1)
                    mode, kind, oid = meta.split()
                    entries[name] = (mode, kind, oid)
        below = collections.defaultdict(dict)
        for path, oid in changes.items():
            head, _, rest = path.partition("/")
            if rest:
                below[head][rest] = oid
            elif entries.get(head, ("", "blob"))[1] != "blob":
                raise Refused(f"{path} is a folder on files, not a file")
            else:
                entries[head] = ("100644", "blob", oid)
        for name, sub in below.items():
            old = entries.get(name)
            if old and old[1] != "tree":
                raise Refused(f"{name} is a file on files, not a folder")
            entries[name] = ("040000", "tree", self.build_tree(old[2] if old else None, sub))
        # The tree object itself, in git's order (a folder sorts as if its name ended in "/"). Written with
        # hash-object, which checks the format only: mktree, even with --missing, fetched a blob it didn't hold
        # on git 2.37.
        body = b"".join(f"{m.lstrip('0')} {n}".encode() + b"\0" + bytes.fromhex(o) for n, (m, k, o) in
                        sorted(entries.items(), key=lambda e: e[0].encode() + (b"/" if e[1][1] == "tree" else b"")))
        return self.g("hash-object", "-t", "tree", "-w", "--stdin", input=body, text=False).stdout.decode().strip()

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
        """Push our tip to REF. On a moved server tip, re-apply our files on it when none of our paths
        changed there; else refuse, naming them, with nothing pushed. Returns "pushed" or "nothing"."""
        for _ in range(attempts):
            tip = self.tip
            if not tip or tip == self.base:
                return "nothing"
            r = self.g("push", "-q", "origin", f"{LOCAL}:{REF}", check=False)
            if r.returncode == 0:
                self.base = tip
                self.g("update-ref", SERVER, tip)
                self.no_unasked_blobs("a push")
                return "pushed"
            server = self.fetch_tip()
            if server == self.base:  # not a moved tip: a real failure
                raise GitFailed(f"pushing files failed: {r.stderr.strip()}")
            if server is None:  # the ref we built on is gone: rebuilding it from our files alone would lose it
                raise Refused(f"the {REF} extract built on is gone from the server. Nothing was pushed; "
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
        tree = self.build_tree(f"{server}^{{tree}}" if server else None, ours)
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
            try:
                print(layout(args.workspace))
            except GitFailed as e:
                print(f"::error::Couldn't tell the repo's layout: the server didn't answer ({e}). Nothing was "
                      "extracted, so nothing can land in the wrong place; the next run tries again.", file=sys.stderr)
                return 1
        else:
            v = FilesView(args.git_dir)
            v.held = v.blobs_on_disk()  # what the run fetched and wrote: a push must add nothing to it
            v.base = v.g("rev-parse", "--verify", "--quiet", SERVER, check=False).stdout.strip() or None
            print(v.push())
    except Refused as e:
        print(f"::error::{e}", file=sys.stderr)
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
