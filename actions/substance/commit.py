#!/usr/bin/env python3
"""Step 7: put one session's substance.jsonl files, and the documents they point to, into its data repo as
one add-only commit, made with git plumbing (a temporary index, never a checkout), on a local branch.

usage: commit.py <state> --repo <data repo> --out <build.py's --out> --branch <new local branch>
                 [--message <file>] [--author "Name <email>"]

It refuses unless:
- build.py's run for this state finished with every check passing (<st>.checks.json ok, every original
  re-hashed), for every bill (no --limit), from this repo's current commit, with no uncommitted changes in
  the session's folder, and with one made_by naming a builder commit without local changes;
- every file to add is new: no path already in the commit, and no file or folder name that differs from
  one already there, or from another added one, only in upper/lower case (a clone on macOS or Windows
  would lose one of them, or merge two folders);
- every document's blob hashes to the sha256 the lines and documents.json name, and has the right size.

Then it checks the commit it made: against its parent, only additions, exactly the files intended, each
blob byte for byte the file it came from. It creates the branch only if it doesn't exist, and never moves
main, the working tree or the repo's own index. Nothing is pushed.
"""
import collections, glob, hashlib, json, os, subprocess, sys, tempfile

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
    if branch.lower() in ("main", "master", "files"):  # "MAIN" too: on macOS or Windows it's the same ref file
        fail(f"the branch must be a new local one, not {branch!r}")
    sess = json.load(open(f"{HERE}/states.json"))[st]["session"]
    rel_base = f"country:us/state:{st}/sessions/{sess}/bills"

    def git(*a, env=None, input=None, text=True):
        r = subprocess.run(["git", "-C", repo, *a], capture_output=True, text=text, input=input,
                           env={**os.environ, **(env or {})})
        if r.returncode:
            fail(f"git {' '.join(a)}: {r.stderr.strip() if text else r.stderr.decode().strip()}")
        return r.stdout

    # 1. The run: complete, checked, from this commit.
    stats = json.load(open(f"{out}/{st}.stats.json"))
    checks = json.load(open(f"{out}/{st}.checks.json"))
    head = git("rev-parse", "HEAD").strip()
    if stats.get("limit"):
        fail(f"the run was a sample (--limit {stats['limit']}), not the whole session")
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
    if subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", f"refs/heads/{branch}"],
                      capture_output=True).returncode == 0:
        fail(f"branch {branch!r} already exists")

    # 2. What to add: every substance.jsonl of the run, and the documents it points to.
    add = {}  # repo path -> (source file, sha256 expected or None)
    files = sorted(glob.glob(f"{out}/{st}/{sess}/*/substance.jsonl"))
    if len(files) != stats["bills"] or len(files) != checks["files"]:
        fail(f"{len(files)} substance.jsonl files, but the run's stats say {stats['bills']} and its checks {checks['files']}")
    for f in files:
        add[f"{rel_base}/{f.split('/')[-2]}/substance.jsonl"] = (f, None)
    docs_path = f"{out}/{st}.documents.json"
    docs = json.load(open(docs_path)) if os.path.exists(docs_path) else {"files": []}
    for d in docs["files"]:
        if d["path"] in add:
            fail(f"{d['path']} listed twice")
        add[d["path"]] = (os.path.join(docs["blobs"], d["blob"]), (d["blob"], d["bytes"]))

    # 3. Add-only: nothing already there, and no two names one clone could confuse.
    have = git("ls-tree", "-r", "--name-only", "-z", "HEAD").split("\0")
    have = [p for p in have if p]
    clash = set(add) & set(have)
    if clash:
        fail(f"{len(clash)} paths already in {head[:12]}, e.g. {sorted(clash)[:3]}")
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

    # 4. Blobs, checked against what the lines say, then a temporary index from HEAD plus the new files.
    entries = []
    for path, (src, want) in sorted(add.items()):
        data = open(src, "rb").read()
        if want and (hashlib.sha256(data).hexdigest(), len(data)) != want:
            fail(f"{src}: sha256 or size isn't what documents.json says for {path}")
        sha1 = git("hash-object", "-w", "--stdin", input=data, text=False).decode().strip()
        entries.append(f"100644 {sha1}\t{path}")
        add[path] = (src, sha1)
    with tempfile.TemporaryDirectory() as tmp:
        env = {"GIT_INDEX_FILE": os.path.join(tmp, "index")}
        git("read-tree", head, env=env)
        git("update-index", "--add", "--index-info", env=env, input="\n".join(entries) + "\n")
        tree = git("write-tree", env=env).strip()

    msg = open(arg("--message")).read() if arg("--message") else (
        f"substance.jsonl: what govbot holds for each bill, and how far to trust it\n\n"
        f"Adds one substance.jsonl to each of the session's {len(files)} bill folders, and the "
        f"{len(docs['files'])} documents they point to. Nothing else changes.\n")
    env = {}
    if arg("--author"):
        name, email = arg("--author").rsplit("<", 1)
        env = {"GIT_AUTHOR_NAME": name.strip(), "GIT_AUTHOR_EMAIL": email.rstrip(">").strip()}
    commit = git("commit-tree", tree, "-p", head, env=env, input=msg).strip()

    # 5. Check the commit: only additions, exactly these files, each blob the file it came from.
    diff = git("diff-tree", "-r", "--no-renames", "-z", "--name-status", head, commit).split("\0")
    diff = [x for x in diff if x]
    status = collections.Counter(diff[0::2])
    got = set(diff[1::2])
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
    for path, (src, sha1) in add.items():
        if git("cat-file", "blob", sha1, text=False) != open(src, "rb").read():
            fail(f"{path}: the commit's bytes differ from {src}")

    git("update-ref", f"refs/heads/{branch}", commit, "")  # "": only if the branch doesn't exist yet
    size = sum(os.path.getsize(src) for src, _ in add.values())
    print(json.dumps({"state": st, "session": sess, "repo": repo, "parent": head, "commit": commit, "branch": branch,
                      "added": len(add), "substance_files": len(files), "documents": len(docs["files"]),
                      "bytes_added": size, "only_additions": True, "pushed": False}, indent=1))


if __name__ == "__main__":
    main()
