#!/usr/bin/env python3
"""The lean layout for a data repo: its originals move off main into refs/govbot/files, at the same paths. Every session
the repo holds moves (most hold one; the older <st>-legislation repos several).
Made with git plumbing (temporary indexes, never a checkout), as two new local branches; nothing is pushed.

usage: lean.py <state> --repo <data repo> --files-branch <new local branch> --main-branch <new local branch>
       lean.py <state> --repo <data repo> --readme-onto <files side tip> --readme-branch <new local branch>
               [--github <org/repo>]

From the repo's HEAD (main), it makes:
- the files commit: a tree holding only the session's bill folders' files/ (the originals and their
  *_extracted.txt), every file the same git object at the same path. Its parent is HEAD, so its history
  says where they came from. Pushed later to refs/govbot/files (`git push origin <it>:refs/govbot/files`).
- the lean main commit: HEAD without those files and nothing else. Its parent is HEAD. Pushed later as
  `main`, after `files`.

It refuses unless HEAD has no uncommitted changes in the session's folder and both branches are new. Then it
checks its own commits: main only deletes, exactly the moved files; the files commit holds exactly those
files, each the same object (mode and blob) as on HEAD. main, the working tree and the repo's index are
never touched.

With --readme-onto, it adds the originals' own README (client-compat section 4: "Originals only, bytes as
received. For the data, use `main`.") as one add-only commit on the files side's tip, last, after
commit.py's documents: the title is main's README heading, the GitHub name comes from the `origin` remote
(or --github), and the line on fetched documents is there only if the branch has files/documents/.
"""
import collections, json, os, re, subprocess, sys, tempfile, textwrap

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sessions

HERE = os.path.dirname(os.path.abspath(__file__))


def arg(name):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else None


def fail(why):
    sys.exit(f"lean.py: refused: {why}")


def files_readme(title, github, rel_base, has_documents, moved_from_main=False):
    """The README.md at the top of the originals (refs/govbot/files), as bytes. rel_base: the one session's bills folder, or None for several.
    moved_from_main: the lean clone's README (the originals were on main before); a fresh repo's never were."""
    folder = (rel_base or "country:us/state:{state}/sessions/{session}/bills").replace("/bills", "/bills/{bill id}/files/")
    where = ("at the same paths they had on `main` before they moved here" if moved_from_main
             else "at the paths of their bills' folders on `main`")
    docs = ("- `files/documents/`: documents (analyses, fiscal notes, committee reports) Govbot fetched after the\n"
            "  session from the links the jurisdiction published; their lines in `substance.jsonl` say when.\n") if has_documents else ""
    linked = ", except the ones Govbot fetched later, under `files/documents/` (below)" if has_documents else ""
    return textwrap.dedent(f"""\
        # {title}: originals

        **Originals only, bytes as received. For the data, use `main`.**

        This is `refs/govbot/files`: the files the jurisdiction's site lists as versions of this session's
        bills (mostly bill texts; some lists also hold amendments, committee reports, vote records or letters),
        as the jurisdiction sent them (PDFs, XML and web pages), {where}:
        `{folder}`.
        Other documents a bill only links to aren't saved yet{linked}.

        - Each bill's `substance.jsonl` on `main` says, line by line, which file here its words were read from
          (`original.path`, with the file's `sha256` and size), so anyone can check a line against its source.
        - `*_extracted.txt`: the text Govbot's extract step read from each original, kept beside it.
        """).encode() + docs.encode() + textwrap.dedent(f"""\

        It isn't a branch, so a clone of the repo doesn't download it; fetch it by name when you need it.

        **Getting one file:** `https://raw.githubusercontent.com/{github}/refs/govbot/files/{{path}}`.
        For a permanent link, use the commit in its place:
        `https://raw.githubusercontent.com/{github}/{{commit}}/{{path}}`, where `{{commit}}` is what
        `git ls-remote https://github.com/{github} refs/govbot/files` prints.
        **Getting them all:** `git fetch --depth 1 origin refs/govbot/files:refs/govbot/files`, then
        `git show refs/govbot/files:{{path}}`.

        Nothing else is here. Data: CC BY 4.0. Credit "Govbot (Chi Hack Night)".
        """).encode()


def readme(st, repo, git):
    onto, branch = arg("--readme-onto"), arg("--readme-branch")
    if not (onto and branch) or branch.lower() in ("main", "master", "files"):
        fail("--readme-onto and a new local --readme-branch (not main, master or files) are needed")
    if subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{branch}"],
                      capture_output=True).returncode == 0:
        fail(f"branch {branch!r} already exists")
    tip = git("rev-parse", "--verify", onto + "^{commit}").strip()
    head = git("rev-parse", "HEAD").strip()
    if subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", head, tip]).returncode:
        fail(f"{onto} isn't built on HEAD {head[:12]}")
    have = [p for p in git("ls-tree", "-r", "--name-only", "-z", tip).split("\0") if p]
    files_re = re.compile(rf"^{sessions.any_bills_re(st)}/[^/]+/files/")
    if any(p.lower() != "readme.md" and not files_re.match(p) for p in have):
        fail(f"{onto} holds more than the bills' files/: not a files side")
    held = {p.split("/")[3] for p in have if files_re.match(p)}  # country:us/state:<st>/sessions/<session>/...
    rel_base = sessions.bills_base(st, held.pop()) if len(held) == 1 else None
    if any(p.lower() == "readme.md" for p in have):
        fail(f"{onto} already has a README")
    m = re.match(r"# (.+)\n", git("show", f"{head}:README.md"))
    if not m:
        fail("main's README.md doesn't start with a '# ' heading to take the title from")
    origin = subprocess.run(["git", "-C", repo, "remote", "get-url", "origin"], capture_output=True, text=True).stdout.strip()
    github = arg("--github") or re.sub(r"\.git$", "", re.sub(r"^.*github\.com[:/]", "", origin))
    if not re.fullmatch(r"[\w.-]+/[\w.-]+", github):
        fail(f"can't tell the GitHub repo from {github!r}: give --github org/repo")
    body = files_readme(m.group(1), github, rel_base, any("/files/documents/" in p for p in have), moved_from_main=True)
    blob = subprocess.run(["git", "-C", repo, "hash-object", "-w", "--stdin"], input=body, capture_output=True,
                          check=True).stdout.decode().strip()
    with tempfile.TemporaryDirectory() as tmp:
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        git("read-tree", tip, env=env)
        git("update-index", "--add", "--cacheinfo", f"100644,{blob},README.md", env=env)
        tree = git("write-tree", env=env).strip()
    msg = ("files: a README for this branch\n\nSays what the branch holds (the originals, bytes as received, at the paths main\n"
           "had them), how substance.jsonl on main points to them, and how to get one\nfile or all of them. Nothing else changes.\n")
    commit = git("commit-tree", tree, "-p", tip, input=msg).strip()
    diff = [x for x in git("diff-tree", "-r", "--no-renames", "-z", "--name-status", tip, commit).split("\0") if x]
    if diff != ["A", "README.md"]:
        fail(f"the README commit isn't README.md added and nothing else: {diff}")
    git("update-ref", f"refs/heads/{branch}", commit, "")
    print(json.dumps({"state": st, "repo": repo, "parent": tip, "commit": commit, "branch": branch,
                      "readme_blob": blob, "github": github, "pushed": False}, indent=1))


def main():
    st = sys.argv[1]
    repo, fb, mb = arg("--repo"), arg("--files-branch"), arg("--main-branch")
    if "--readme-onto" in sys.argv:
        def git(*a, env=None, input=None):
            r = subprocess.run(["git", "-C", repo, *a], capture_output=True, text=True, input=input,
                               env={**os.environ, **(env or {})})
            if r.returncode:
                fail(f"git {' '.join(a)}: {r.stderr.strip()}")
            return r.stdout
        return readme(st, repo, git)
    if not (repo and fb and mb) or fb == mb:
        fail("--repo, --files-branch and --main-branch (two different names) are all needed")
    for b in (fb, mb):
        if b.lower() in ("main", "master", "files"):
            fail(f"the branches must be new local ones, not {b!r} (they're pushed to main and files later)")
    rel_base = sessions.sessions_base(st)
    moved_re = re.compile(rf"^{sessions.any_bills_re(st)}/[^/]+/files/")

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
        fail(f"nothing under {rel_base}/*/bills/*/files/ at {head[:12]}")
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

    sess = sorted({p.split("/")[3] for p in moved})
    n_bills = len({"/".join(p.split("/")[:6]) for p in moved})  # country:us/state:<st>/sessions/<s>/bills/<bill>
    whose = "this session's bills" if len(sess) == 1 else f"the bills of {len(sess)} sessions"
    fetched = (", the documents Govbot fetched later under files/documents/" if any("/files/documents/" in p for p in moved)
               else "")
    files_msg = (f"files: the originals of {whose}, moved off main\n\n"
                 f"The {len(moved)} files under the {n_bills} bill folders' files/ (the files listed as the bills' "
                 f"versions, as the jurisdiction sent them{fetched}, and their *_extracted.txt), at the same paths, as they were on main at {head[:12]}. "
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
    print(json.dumps({"state": st, "sessions": sess, "repo": repo, "parent": head,
                      "files_commit": files_commit, "files_branch": fb,
                      "main_commit": main_commit, "main_branch": mb,
                      "moved": len(moved), "bills": n_bills, "pushed": False}, indent=1))


if __name__ == "__main__":
    main()
