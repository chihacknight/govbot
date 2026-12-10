#!/usr/bin/env python3
"""The lean layout for one session's data repo: its originals move to a `files` branch, at the same paths.
Made with git plumbing (temporary indexes, never a checkout), as two new local branches; nothing is pushed.

usage: lean.py <state> --repo <data repo> --files-branch <new local branch> --main-branch <new local branch>

From the repo's HEAD (main), it makes:
- the files commit: a tree holding only the session's bill folders' files/ (the originals and their
  *_extracted.txt), every file the same git object at the same path. Its parent is HEAD, so its history
  says where they came from. Pushed later as `files`.
- the lean main commit: HEAD without those files and nothing else. Its parent is HEAD. Pushed later as
  `main`, after `files`.

It refuses unless HEAD has no uncommitted changes in the session's folder and both branches are new. Then it
checks its own commits: main only deletes, exactly the moved files; the files commit holds exactly those
files, each the same object (mode and blob) as on HEAD. main, the working tree and the repo's index are
never touched.
"""
import collections, json, os, re, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))


def arg(name):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None


def fail(why):
    sys.exit(f"lean.py: refused: {why}")


def main():
    st = sys.argv[1]
    repo, fb, mb = arg("--repo"), arg("--files-branch"), arg("--main-branch")
    if not (repo and fb and mb) or fb == mb:
        fail("--repo, --files-branch and --main-branch (two different names) are all needed")
    for b in (fb, mb):
        if b.lower() in ("main", "master", "files"):
            fail(f"the branches must be new local ones, not {b!r} (they're pushed to main and files later)")
    sess = json.load(open(f"{HERE}/states.json"))[st]["session"]
    rel_base = f"country:us/state:{st}/sessions/{sess}/bills"
    moved_re = re.compile(rf"^{re.escape(rel_base)}/[^/]+/files/")

    def git(*a, env=None, input=None):
        r = subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True, input=input,
                           env={**os.environ, **(env or {})})
        if r.returncode:
            fail(f"git {' '.join(a)}: {r.stderr.strip()}")
        return r.stdout

    head = git("rev-parse", "HEAD").strip()
    if git("status", "--porcelain", "--", rel_base).strip():
        fail(f"uncommitted changes in {rel_base}")
    for b in (fb, mb):
        if subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{b}"],
                          capture_output=True).returncode == 0:
            fail(f"branch {b!r} already exists")

    rows = {}  # path -> "mode type sha"
    for row in git("ls-tree", "-r", "-z", head).split("\0"):
        if row:
            meta, path = row.split("\t", 1)
            rows[path] = meta
    moved = {p: m for p, m in rows.items() if moved_re.match(p)}
    if not moved:
        fail(f"nothing under {rel_base}/*/files/ at {head[:12]}")
    if any(not m.startswith("100644 blob") for m in moved.values()):
        fail("a file to move isn't a plain file (100644 blob)")
    stray = [p for p in rows if "/files/" in p and p not in moved]
    if stray:
        fail(f"{len(stray)} files/ paths outside the session's bill folders, e.g. {stray[:3]}")

    with tempfile.TemporaryDirectory() as tmp:
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "files.index")}
        git("read-tree", "--empty", env=env)
        git("update-index", "--add", "--index-info", env=env,
            input="".join(f"100644 {m.split()[2]}\t{p}\n" for p, m in sorted(moved.items())))
        files_tree = git("write-tree", env=env).strip()
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "main.index")}
        git("read-tree", head, env=env)
        git("update-index", "--index-info", env=env,  # mode 0: remove the path from the index
            input="".join(f"0 {'0' * 40}\t{p}\n" for p in sorted(moved)))
        main_tree = git("write-tree", env=env).strip()

    n_bills = len({p[len(rel_base) + 1:].split("/")[0] for p in moved})
    files_msg = (f"files: the originals of this session's bills, moved off main\n\n"
                 f"The {len(moved)} files under the {n_bills} bill folders' files/ (the documents as the state sent "
                 f"them, and their *_extracted.txt), at the same paths, as they were on main at {head[:12]}. "
                 f"main no longer holds them; each bill's substance.jsonl says which file on this branch "
                 f"each line was read from.\n")
    main_msg = (f"Lean layout: the originals move to the files branch\n\n"
                f"Removes the {len(moved)} files under the {n_bills} bill folders' files/; the files branch holds "
                f"them, unchanged, at the same paths. Nothing else changes.\n")
    files_commit = git("commit-tree", files_tree, "-p", head, input=files_msg).strip()
    main_commit = git("commit-tree", main_tree, "-p", head, input=main_msg).strip()

    # Check both commits against HEAD.
    diff = [x for x in git("diff-tree", "-r", "--no-renames", "-z", "--name-status", head, main_commit).split("\0") if x]
    status, paths = collections.Counter(diff[0::2]), set(diff[1::2])
    if set(status) != {"D"} or paths != set(moved):
        fail(f"lean main isn't exactly the moved files deleted: {dict(status)}")
    got = {}
    for row in git("ls-tree", "-r", "-z", files_commit).split("\0"):
        if row:
            meta, path = row.split("\t", 1)
            got[path] = meta
    if got != moved:
        fail("the files commit doesn't hold exactly the moved files, each the same object")

    git("update-ref", f"refs/heads/{fb}", files_commit, "")
    git("update-ref", f"refs/heads/{mb}", main_commit, "")
    print(json.dumps({"state": st, "session": sess, "repo": repo, "parent": head,
                      "files_commit": files_commit, "files_branch": fb,
                      "main_commit": main_commit, "main_branch": mb,
                      "moved": len(moved), "bills": n_bills, "pushed": False}, indent=1))


if __name__ == "__main__":
    main()
