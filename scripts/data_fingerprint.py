#!/usr/bin/env python3
"""Fingerprint of everything the bill-data build reads, so a deploy can skip the 17-minute step.

deploy-docs.yml clones ~80 data repos (tens of GB), tags them and builds data.json. When no data
repo has a new commit and none of the scripts that build data.json changed, the previous
build's data.json is still exactly right, so the clone/tag/build steps can be skipped and the
cached data reused. This prints (and optionally records) one sha256 that changes when:

* any data repo's remote HEAD changes (``git ls-remote``, ~0.3 s each, run in parallel),
* any pipeline file in INPUT_FILES changes (the scripts and configs that shape data.json),
* the calendar day (UTC) changes: Chicago's council matters and the govbot CLI nightly come
  from sources this script can't see, so the data is rebuilt at least once a day.

A repo whose HEAD can't be read makes the fingerprint unknowable: it exits 3 and prints nothing,
and the workflow then does the full build.

Usage:
    python3 scripts/data_fingerprint.py                       # print the fingerprint
    python3 scripts/data_fingerprint.py --compare FILE        # exit 0 if FILE holds the same one, 1 if not
    python3 scripts/data_fingerprint.py --write FILE          # record it
"""
import argparse
import datetime as dt
import hashlib
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))

INPUT_FILES = [
    "scripts/build_dashboard_data.py", "scripts/build_chicago_matters.py", "scripts/tag_dashboard_repo.sh",
    "scripts/filter_new_bills.py", "scripts/govbot-dashboard.yml", "scripts/dashboard_tags.json",
    "scripts/data_repos.py", "actions/pipeline-manager/jurisdictions.yml",
]


def data_repos():
    """Every data repo `govbot clone all` fetches: each state's old repo plus its session pairs."""
    import data_repos as d
    out = set()
    for v in d.repo_map().values():
        out.add(v["repo"])
        out.update(v["sessions"].values())
    return sorted(out)


def remote_head(repo):
    """The commit SHA of the repo's default branch on GitHub, or None when it can't be read."""
    r = subprocess.run(["git", "ls-remote", f"https://github.com/{repo}", "HEAD"],
                       capture_output=True, text=True, timeout=60, check=False)
    first = r.stdout.split()
    return first[0] if r.returncode == 0 and first else None


def fingerprint(heads, files, day):
    """sha256 over the repo heads, each input file's bytes and the day. Pure."""
    h = hashlib.sha256()
    for repo, sha in sorted(heads.items()):
        h.update(f"head {repo} {sha}\n".encode())
    for name, data in sorted(files.items()):
        h.update(f"file {name} {hashlib.sha256(data).hexdigest()}\n".encode())
    h.update(f"day {day}\n".encode())
    return h.hexdigest()


def compute(root=ROOT, repos=None, head=remote_head, today=None, workers=16):
    repos = data_repos() if repos is None else repos
    with ThreadPoolExecutor(workers) as ex:
        heads = dict(zip(repos, ex.map(head, repos)))
    missing = [r for r, s in heads.items() if not s]
    if missing:
        return None, missing
    files = {n: (Path(root) / n).read_bytes() for n in INPUT_FILES}
    return fingerprint(heads, files, (today or dt.datetime.now(dt.timezone.utc).date()).isoformat()), []


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--compare", metavar="FILE")
    ap.add_argument("--write", metavar="FILE")
    args = ap.parse_args()
    fp, missing = compute()
    if fp is None:
        print(f"could not read the HEAD of {len(missing)} repos: {', '.join(missing[:5])}", file=sys.stderr)
        return 3
    print(fp)
    if args.write:
        Path(args.write).parent.mkdir(parents=True, exist_ok=True)
        Path(args.write).write_text(fp + "\n")
    if args.compare:
        p = Path(args.compare)
        return 0 if p.is_file() and p.read_text().strip() == fp else 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
