#!/usr/bin/env python3
"""Step 7: put one session's substance.jsonl files, and the documents they point to, into its data repo,
made with git plumbing (temporary indexes, never a checkout), on new local branches. Nothing is pushed.

For a session's first substance commit only (the lean pilot's, a repo's first build): every path must be new.
A rebuild rewrites each bill's substance.jsonl whole and is committed like any other change to the repo
(govbot extract's two-branch mode does that in CI); commit.py refuses it.

usage: commit.py <state> --repo <data repo> --out <build.py's --out> --branch <new local branch>
                 [--onto <lean main> --files-onto <files commit> --files-branch <new local branch>]
                 [--message <file>] [--author "Name <email>"]

Where the lines say the originals are (original.branch, build.py's --originals-on) decides the commits:
- "main": one add-only commit on HEAD, with the substance.jsonl files and the documents.
- "files" (the lean layout, after lean.py): the documents as one add-only commit on lean.py's files commit
  (--files-onto), and the substance.jsonl files as one add-only commit on lean.py's lean main (--onto).
  Both must be made directly on HEAD: lean main is HEAD minus every bill's files/ and nothing else, and the
  files commit holds exactly those files, each the same object.

It refuses unless:
- build.py's run for this state finished with every check passing (<st>.checks.json ok, every original
  re-hashed), for every bill (no --limit), from this repo's current commit (HEAD), with no uncommitted
  changes in the session's folder, and with one made_by naming a builder commit without local changes;
- the lines name originals on one branch only;
- every file to add is new: no path already in the commit, and no file or folder name that differs from
  one already there, or from another added one, only in upper/lower case (a clone on macOS or Windows
  would lose one of them, or merge two folders);
- every document's blob hashes to the sha256 the lines and documents.json name, and has the right size.

Then it checks what it made: against its parent, each commit only adds, exactly the files intended, each
blob byte for byte the file it came from; and every original a line names is in the commit that holds it
(main's, or the files branch's) with the sha256 and size the line says. It creates branches only if they
don't exist, and never moves main, the working tree or the repo's own index.
"""
import collections, glob, hashlib, json, os, re, subprocess, sys, tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sessions

HERE = os.path.dirname(os.path.abspath(__file__))


def arg(name, default=None):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default


def fail(why):
    sys.exit(f"commit.py: refused: {why}")


def main():
    st = sys.argv[1]
    repo, out, branch = arg("--repo"), arg("--out"), arg("--branch")
    if not (repo and out and branch):
        fail("--repo, --out and --branch are all needed")
    files_branch = arg("--files-branch")
    for b in filter(None, (branch, files_branch)):
        if b.lower() in ("main", "master", "files"):  # "MAIN" too: on macOS or Windows it's the same ref file
            fail(f"the branch must be a new local one, not {b!r}")
    if not os.path.exists(f"{out}/{st}.stats.json"):
        fail(f"no {out}/{st}.stats.json: run build.py first")
    stats = json.load(open(f"{out}/{st}.stats.json"))
    # The session the run built (its stats say); a run from before they did: the repo's only session.
    try:
        sess = stats.get("session") or sessions.pick(repo, st)
    except ValueError as e:
        fail(str(e))
    rel_base = sessions.bills_base(st, sess)
    moved_re = re.compile(rf"^{re.escape(rel_base)}/[^/]+/files/")

    def git(*a, env=None, input=None, text=True):
        r = subprocess.run(["git", "-C", repo, *a], capture_output=True, text=text, input=input,
                           env={**os.environ, **(env or {})})
        if r.returncode:
            fail(f"git {' '.join(a)}: {r.stderr.strip() if text else r.stderr.decode().strip()}")
        return r.stdout

    def tree_of(rev):
        rows = {}
        for row in git("ls-tree", "-r", "-z", rev).split("\0"):
            if row:
                meta, path = row.split("\t", 1)
                rows[path] = meta
        return rows

    # 1. The run: complete, checked, from this commit.
    checks = json.load(open(f"{out}/{st}.checks.json"))
    head = git("rev-parse", "HEAD").strip()
    if stats.get("limit"):
        fail(f"the run was a sample (--limit {stats['limit']}), not the whole session")
    if stats.get("only_bills") or stats.get("files_root"):
        fail("the run built only some bills (--bills) or read originals outside the repo (--files-root): that's extract's run, not one to commit here")
    if not checks["ok"]:
        fail(f"{out}/{st}.checks.json is not ok")
    if checks["originals"]["rehash"] != "all":
        fail("the run re-hashed only a sample of the originals; re-run without --rehash-sample")
    if stats.get("repo_commit") != head:
        fail(f"the run read the repo at {stats.get('repo_commit')}, but its HEAD is now {head}")
    if stats.get("repo_changes") or git("status", "--porcelain", "--", rel_base).strip():
        fail(f"the repo has uncommitted changes in {rel_base}: the run didn't read what HEAD holds")
    if len(checks["made_by"]) != 1 or "+local changes" in checks["made_by"][0]:
        fail(f"made_by must be one builder commit without local changes, not {checks['made_by']}")
    if checks["made_by"] != [stats.get("made_by")] or checks["lines"] != stats.get("lines"):
        fail(f"{out}/{st}.checks.json is not from this run's stats.json (made_by {checks['made_by']} vs "
             f"{stats.get('made_by')!r}, lines {checks['lines']} vs {stats.get('lines')}): re-run build.py")
    for b in filter(None, (branch, files_branch)):
        if subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{b}"],
                          capture_output=True).returncode == 0:
            fail(f"branch {b!r} already exists")

    # 2. What to add: every substance.jsonl of the run, and the documents it points to; and where the lines
    # say their originals are.
    files = sorted(glob.glob(f"{out}/{st}/{sess}/*/substance.jsonl"))
    if not files:
        fail(f"no substance.jsonl under {out}/{st}/{sess}: nothing to commit")
    if len(files) != stats["bills"] or len(files) != checks["files"]:
        fail(f"{len(files)} substance.jsonl files, but the run's stats say {stats['bills']} and its checks {checks['files']}")
    substance = {f"{rel_base}/{f.split('/')[-2]}/substance.jsonl": (f, None) for f in files}
    docs_path = f"{out}/{st}.documents.json"
    docs = json.load(open(docs_path)) if os.path.exists(docs_path) else {"files": []}
    documents = {}
    for d in docs["files"]:
        if d["path"] in documents or d["path"] in substance:
            fail(f"{d['path']} listed twice")
        documents[d["path"]] = (os.path.join(docs["blobs"], d["blob"]), (d["blob"], d["bytes"]))
    originals = collections.defaultdict(set)  # path -> {(sha256, bytes)}
    branches = set()
    for f in files:
        for raw in open(f, encoding="utf-8"):
            o = json.loads(raw).get("original")
            if o:
                branches.add(o["branch"])
                originals[o["path"]].add((o["sha256"], o.get("bytes")))
    if len(branches) > 1:
        fail(f"the lines name originals on more than one branch: {sorted(branches)}")
    if branches - {"main", "files"}:
        fail(f"the lines name originals on {sorted(branches)}: only main or files is known")
    on_files = branches == {"files"}

    # 3. Where each part goes. Originals on main: everything onto HEAD. Originals on files (the lean layout,
    # lean.py): the documents onto the files commit, substance.jsonl onto the lean main commit; both must be
    # lean.py's, made from HEAD: lean main = HEAD minus every bill's files/, the files commit = exactly those.
    main_parent = git("rev-parse", "--verify", (arg("--onto") or "HEAD") + "^{commit}").strip()
    if on_files:
        if not (files_branch and arg("--files-onto") and arg("--onto")):
            fail("the lines' originals are on 'files': --onto <lean main>, --files-onto <files commit> and "
                 "--files-branch <new branch> are needed")
        files_parent = git("rev-parse", "--verify", arg("--files-onto") + "^{commit}").strip()
        for c in (main_parent, files_parent):
            if git("rev-list", "--parents", "-n", "1", c).split()[1:] != [head]:
                fail(f"{c[:12]} isn't a commit made directly on HEAD {head[:12]} (lean.py's)")
        before = tree_of(head)
        moved = {p: m for p, m in before.items() if moved_re.match(p)}
        after = tree_of(main_parent)
        if set(after) != set(before) - set(moved) or any(after[p] != before[p] for p in after):
            fail(f"--onto {main_parent[:12]} isn't HEAD minus the bills' files/ and nothing else")
        if tree_of(files_parent) != moved:
            fail(f"--files-onto {files_parent[:12]} doesn't hold exactly HEAD's files/, each the same object")
        parts = [(files_branch, files_parent, documents), (branch, main_parent, substance)]
    else:
        if main_parent != head or files_branch or arg("--files-onto"):
            fail("the lines' originals are on 'main': the commit goes onto HEAD, with no files branch")
        parts = [(branch, head, {**substance, **documents})]

    msgs = {
        "substance": (f"substance.jsonl: what govbot holds for each bill, and how far to trust it\n\n"
                      f"Adds one substance.jsonl to each of the session's {len(files)} bill folders"
                      + ("" if on_files else f", and the {len(documents)} documents they point to")
                      + ". Nothing else changes.\n"),
        "documents": (f"files: the {len(documents)} documents the bills' substance.jsonl point to\n\n"
                      f"Fetched by govbot after the session from the links the jurisdiction published; each one's "
                      f"lines say when, and what it was checked for. Nothing else changes.\n"),
    }
    if arg("--message"):
        msgs["substance"] = open(arg("--message")).read()
    env = {}
    if arg("--author"):
        name, email = arg("--author").rsplit("<", 1)
        env = {"GIT_AUTHOR_NAME": name.strip(), "GIT_AUTHOR_EMAIL": email.rstrip(">").strip()}

    made = {}
    for name, parent, add in parts:
        if not add:
            made[name] = parent  # nothing to add there (no documents): the branch starts at the parent
            continue
        made[name] = add_commit(git, parent, dict(add), msgs["documents" if add is documents else "substance"], env)

    # 4. Every original a line names is in the commit that holds it, byte for byte (sha256 and size).
    holder = made[files_branch] if on_files else made[branch]
    paths = sorted(originals)
    out_b = git("cat-file", "--batch", input="".join(f"{holder}:{p}\n" for p in paths).encode(), text=False)
    i = 0
    for p in paths:
        j = out_b.index(b"\n", i)
        hdr = out_b[i:j].split()
        if hdr[-1] == b"missing":
            fail(f"{p}: a line's original isn't in {holder[:12]}")
        n = int(hdr[2])
        data = out_b[j + 1:j + 1 + n]
        i = j + 1 + n + 1
        for sha, size in originals[p]:
            if sha != hashlib.sha256(data).hexdigest() or (size is not None and size != n):
                fail(f"{p}: sha256 or size in {holder[:12]} isn't what a line says")

    for name, _, _ in parts:
        git("update-ref", f"refs/heads/{name}", made[name], "")  # "": only if the branch doesn't exist yet
    size = sum(os.path.getsize(src) for _, _, add in parts for src, _ in add.values())
    print(json.dumps({"state": st, "session": sess, "repo": repo, "read_at": head,
                      "originals_on": "files" if on_files else "main",
                      "commits": {name: {"parent": parent, "commit": made[name], "added": len(add)} for name, parent, add in parts},
                      "substance_files": len(files), "documents": len(documents), "bytes_added": size,
                      "originals_checked": len(paths), "only_additions": True, "pushed": False}, indent=1))


def add_commit(git, parent, add, msg, env):
    """One add-only commit on parent: refused if a path is already there, or a file or folder name differs from
    another only in case; then checked: only additions, exactly these files, each blob byte for byte."""
    have = [p for p in git("ls-tree", "-r", "--name-only", "-z", parent).split("\0") if p]
    clash = set(add) & set(have)
    if clash:
        fail(f"{len(clash)} paths already in {parent[:12]}, e.g. {sorted(clash)[:3]}: commit.py makes first "
             f"commits only; a rebuild is committed like any other change")

    def folders(p):
        parts = p.split("/")[:-1]
        return ["/".join(parts[:i]) + "/" for i in range(1, len(parts) + 1)]
    old_names = set(have) | {f for p in have for f in folders(p)}
    new_names = (set(add) | {f for p in add for f in folders(p)}) - old_names
    folded = collections.defaultdict(set)
    for p in old_names | new_names:  # files and folders: "bills/hb1/" beside "bills/HB1/" is one folder on macOS
        folded[p.lower()].add(p)
    case = [sorted(v) for v in folded.values() if len(v) > 1 and v & new_names]
    if case:
        fail(f"{len(case)} added files or folders differ from another only in case, e.g. {case[:3]}")

    entries = []
    for path, (src, want) in sorted(add.items()):
        data = open(src, "rb").read()
        if want and (hashlib.sha256(data).hexdigest(), len(data)) != want:
            fail(f"{src}: sha256 or size isn't what documents.json says for {path}")
        sha1 = git("hash-object", "-w", "--stdin", input=data, text=False).decode().strip()
        entries.append(f"100644 {sha1}\t{path}")
        add[path] = (src, sha1)
    with tempfile.TemporaryDirectory() as tmp:
        ienv = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        git("read-tree", parent, env=ienv)
        git("update-index", "--add", "--index-info", env=ienv, input="\n".join(entries) + "\n")
        tree = git("write-tree", env=ienv).strip()
    commit = git("commit-tree", tree, "-p", parent, env=env, input=msg).strip()

    diff = [x for x in git("diff-tree", "-r", "--no-renames", "-z", "--name-status", parent, commit).split("\0") if x]
    status, got = collections.Counter(diff[0::2]), set(diff[1::2])
    if set(status) != {"A"} or got != set(add):
        fail(f"the commit isn't exactly the additions intended: {dict(status)}, "
             f"{len(got - set(add))} unexpected, {len(set(add) - got)} missing")
    listing = {}
    for row in git("ls-tree", "-r", "-z", commit, "--", *sorted({p.rsplit('/', 1)[0] for p in add})).split("\0"):
        if row:
            meta, path = row.split("\t", 1)
            listing[path] = meta.split()[2]
    for path, (src, sha1) in add.items():
        if listing.get(path) != sha1:
            fail(f"{path}: the commit's blob isn't the one made from {src}")
        if git("cat-file", "blob", sha1, text=False) != open(src, "rb").read():
            fail(f"{path}: the commit's bytes differ from {src}")
    return commit


if __name__ == "__main__":
    main()
