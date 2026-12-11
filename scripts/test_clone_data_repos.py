#!/usr/bin/env python3
"""Offline test for clone_data_repos.sh, against local git repos served over file://.

Each case is a repo the deploy can meet: a normal one (cloned without files/), a
required or optional repo that isn't there, an empty one, a folder already there,
and a fetch that delivers less than it was asked for. The step summary and the
annotations, with paths and sizes taken out, are compared with
__snapshots__/clone_data_repos/summary.md (UPDATE_SNAPSHOTS=1 rewrites it).

Run: python3 -m pytest scripts/test_clone_data_repos.py, or python3 scripts/test_clone_data_repos.py
"""
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "clone_data_repos.sh"
SNAPSHOT = HERE / "__snapshots__" / "clone_data_repos" / "summary.md"
BILL = "country:us/state:zz/sessions/1/bills/HB1"
GIT = shutil.which("git")
# No user or system git config (a credential helper, a default branch name, ...).
ENV = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
ENV.pop("GITHUB_STEP_SUMMARY", None)


def git(*args, cwd=None):
    subprocess.run([GIT, *args], cwd=cwd, env=ENV, check=True, capture_output=True)


def mirror(root: Path) -> Path:
    """own/full (a bill's metadata, plus an original under files/) and own/empty (no commit)."""
    work = root / "work"
    (work / BILL / "files").mkdir(parents=True)
    (work / BILL / "metadata.json").write_text('{"id": "HB1"}\n')
    (work / BILL / "files" / "original.pdf").write_bytes(os.urandom(4096))
    (work / "README.md").write_text("zz\n")
    git("init", "-q", "-b", "main", cwd=work)
    git("add", "-A", cwd=work)
    git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "one", cwd=work)
    base = root / "mirror"
    git("clone", "-q", "--bare", str(work), str(base / "own" / "full.git"))
    git("init", "-q", "--bare", "-b", "main", str(base / "own" / "empty.git"))
    for name in ("full", "empty"):
        for key in ("uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"):
            git("config", key, "true", cwd=base / "own" / f"{name}.git")
    return base


def run(base: Path, repos_dir: Path, lines, path=None):
    tmp = base.parent / "tmpdir"  # the script's own temporary folder goes here, and must be gone after
    tmp.mkdir(exist_ok=True)
    env = {**ENV, "GOVBOT_CLONE_BASE_URL": f"file://{base}/", "TMPDIR": str(tmp)}  # the trailing / is dropped
    if path:
        env["PATH"] = f"{path}{os.pathsep}{env['PATH']}"
    r = subprocess.run(["bash", str(SCRIPT), str(repos_dir)], input="".join(l + "\n" for l in lines),
                       env=env, capture_output=True, text=True)
    assert not list(tmp.iterdir()), f"left behind: {list(tmp.iterdir())}"
    return r


def normalized(out: str, root: Path) -> str:
    text = out[out.index("### Data repos"):].rstrip("\n").replace(str(root), "<tmp>")  # not the df lines
    text = re.sub(r"\(\s*[\d.]+[BKMG]i? on disk\)", "(<size> on disk)", text)
    return re.sub(r"\.[A-Za-z0-9]{6}/", ".XXXXXX/", text) + "\n"  # set-aside folders


def test_the_cases_and_the_summary():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        base = mirror(root)
        repos = root / "repos"
        (repos / "here").mkdir(parents=True)
        (repos / "here" / "kept.txt").write_text("left alone\n")
        r = run(base, repos, [
            "own/full full required",
            "own/full here optional",       # its folder is already there
            "own/gone-history gone-history required",
            "own/gone-pair gone-pair optional",
            "own/empty empty optional",
            "own/empty empty-required",     # no third word: required
        ])
        assert r.returncode == 0, r.stderr

        full = repos / "full"
        assert (full / BILL / "metadata.json").read_text() == '{"id": "HB1"}\n'
        assert not (full / BILL / "files").exists()
        has_pdf = subprocess.run([GIT, "-C", str(full), "cat-file", "-e", f"HEAD:{BILL}/files/original.pdf"],
                                 env=ENV, capture_output=True)
        assert has_pdf.returncode != 0, "the original came down"
        assert (repos / "here" / "kept.txt").read_text() == "left alone\n"
        assert sorted(p.name for p in repos.iterdir()) == ["full", "here"]  # the empty clones are gone
        assert not (root / "repos.failed").exists()
        assert "::error::a required repo is not on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/gone-history" in r.stdout
        assert "::warning::not on GitHub, not in the site: own/gone-pair" in r.stdout
        assert "::error::a required repo is empty on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/empty" in r.stdout

        got = normalized(r.stdout, root)
        if os.environ.get("UPDATE_SNAPSHOTS"):
            SNAPSHOT.parent.mkdir(parents=True, exist_ok=True)
            SNAPSHOT.write_text(got)
        assert got == SNAPSHOT.read_text(), f"summary changed (UPDATE_SNAPSHOTS=1 to accept):\n{got}"


def test_a_failed_clone_is_set_aside_not_counted_and_an_error_when_required():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        base = mirror(root)
        # A git whose batch fetch silently leaves out the first file it was asked for, and
        # whose clone of a folder named "hangs-up*" fails as if the connection dropped.
        fake = root / "fakegit"
        fake.mkdir()
        (fake / "git").write_text(
            "#!/bin/bash\n"
            'case " $* " in\n'
            '  *" clone "*"/hangs-up"*) echo "fatal: the remote end hung up unexpectedly" >&2; exit 128 ;;\n'
            f'  *" fetch "*" --stdin "*) read -r _; exec "{GIT}" "$@" ;;\n'
            f'  *) exec "{GIT}" "$@" ;;\n'
            "esac\n")
        (fake / "git").chmod(0o755)
        repos = root / "repos"
        r = run(base, repos, ["own/full full required", "own/full full-pair optional",
                              "own/full hangs-up required", "own/full hangs-up-pair optional"], path=fake)
        assert r.returncode == 0, r.stderr
        assert "cloned 0 " in r.stdout and "failed 4." in r.stdout, r.stdout
        # The same for a clone that fails outright (not "not found"): error if required, warning if not.
        assert "::error::a required repo did not clone, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/full: fatal: the remote end hung up" in r.stdout, r.stdout
        assert "::warning::did not clone, not in the site: own/full: fatal: the remote end hung up" in r.stdout, r.stdout
        assert "- own/full (required): 1 of its 2 files outside files/ didn't arrive" in r.stdout, r.stdout
        # A required repo that fails is an error (its state's history is gone), an optional one a warning.
        assert "::error::a required repo did not clone, so the history of its state (for a one-repo state, the whole state) is missing from the site: own/full: 1 of its 2" in r.stdout, r.stdout
        assert "::warning::did not clone, not in the site: own/full: 1 of its 2" in r.stdout, r.stdout
        assert not (repos / "full").exists() and not (repos / "full-pair").exists()
        assert len(list((root / "repos.failed").glob("full.*/full/.git"))) == 1
        assert len(list((root / "repos.failed").glob("full-pair.*/full-pair/.git"))) == 1


def test_no_repos_on_stdin_is_an_error():
    with tempfile.TemporaryDirectory() as tmp:
        r = subprocess.run(["bash", str(SCRIPT), tmp], input="\n", env=ENV, capture_output=True, text=True)
        assert r.returncode == 2 and "no repos on stdin" in r.stdout


if __name__ == "__main__":
    test_the_cases_and_the_summary()
    test_a_failed_clone_is_set_aside_not_counted_and_an_error_when_required()
    test_no_repos_on_stdin_is_an_error()
    print("ok - clone_data_repos: all cases passed")
