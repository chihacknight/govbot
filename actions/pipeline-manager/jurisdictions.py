#!/usr/bin/env python3
"""
Session repo pairs from jurisdictions.yml (repo reorg, step 5). Replaces apply.py.

Every `sessions:` entry of a state in jurisdictions.yml is one pair:

    govbot-openstates-scrapers/<st>-<id>-scraper   runs the OpenStates scrapers with session=<id>
    govbot-data/<st>-<id>                          the formatted bills for that session

    python3 jurisdictions.py plan  [--session tx-90r ...]   dry run; reads GitHub, writes nothing
    python3 jurisdictions.py render [-o DIR]                render every pair's files (offline)
    python3 jurisdictions.py apply --session tx-90r ...     create or update the named pairs

What it will and won't do:
- It only ever writes to the session pairs it generates. A state's `old_repos` (status
  `history` or `manual`) are never written: the tool refuses any target that is one of them.
- It never deletes a repository. There is no delete code in this file (a test checks).
  Updating a pair replaces its `.github/` folder with the rendered one; data is untouched.
- It creates a repo only after moved.refuse_to_create confirms the name is free (a 404),
  so a name that redirects to a moved repo is never taken. Repos are created public: the
  orgs' secrets are shared with public repos.
- It updates a repo only when GitHub answers with exactly that name (no redirect).
- When it has just created a pair's scraper repo (not on an update, and not for a `schedule: manual`
  pair), it starts that repo's first scrape once (start_first_scrape). A failed start only warns.
"""

import argparse
import contextlib
import datetime
import importlib.util
import io
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
CONFIG = HERE / "jurisdictions.yml"
GITHUB = "https://github.com"  # clone base; the tests point it at local repos
MARKER_OPEN, MARKER_CLOSE = "✏️{", "}✏️"
SESSION_ID = re.compile(r"^[A-Za-z0-9._-]+$")
SCRAPERS = re.compile(r"^[a-z_]+( [a-z_]+)*$")
CRON = re.compile(r"^\S+ \S+ \S+ \S+ \S+$")
RUNNERS = {  # jurisdictions.yml runner -> the templates' (runner, force_self_hosted)
    "github": ("ubuntu-latest", "false"),
    "proxy": ("self-hosted", "false"),
    "self-hosted": ("self-hosted", "true"),
}
OVERRIDABLE = {"scrapers", "runner", "scrape_timeout_minutes", "docker_image", "toolkit_branch",
               "extract_runner", "local_reason"}
# patch: our fix of an OpenStates scraper, run until upstream releases it (README.md, "Patched and local
# scrapers"; the stages are in jurisdictions.schema.json). Session-level only.
PATCH_STAGES = ("test", "running-patched", "upstream", "watching", "back")
PATCH_ON_OUR_IMAGE = {"running-patched", "upstream", "watching"}  # published from our pinned image
PATCH_FIELDS = {"stage", "fixes", "fork_branch", "fix_commit", "base_upstream", "our_issue", "our_pr", "since",
                "checked", "checked_commit", "checked_notes"}
# "Checked" (README.md, "Checked"; Tamara 2027-01-01): judged by hand, recorded as these three together. Ready for upstream once
# checked_commit is the entry's fix_commit (the state auditor reads it).
PATCH_CHECKED = ("checked", "checked_commit", "checked_notes")
PATCH_REQUIRED = {"stage", "fixes", "fork_branch", "fix_commit", "base_upstream", "since"}
# All used with fullmatch: `$` alone would let a trailing line break through.
FORK_BRANCH = re.compile(r"([A-Za-z0-9-]+/[A-Za-z0-9._-]+):([A-Za-z0-9._/-]+)")
GITHUB_REF = re.compile(r"([A-Za-z0-9-]+/[A-Za-z0-9._-]+)#([0-9]+)")
COMMIT = re.compile(r"[0-9a-f]{7,40}")
DATE = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
OUR_PACKAGE = "ghcr.io/govbot-openstates-scrapers/openstates-scrapers"  # private; see actions/scrape/action.yml
PINNED = re.compile(re.escape(OUR_PACKAGE) + r"@sha256:[0-9a-f]{64}")
PATCH_NOTICE = MARKER_OPEN + " locale.patch_notice " + MARKER_CLOSE  # in the data repo's README template


def _load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


render_mod = _load("render")
moved_mod = _load("moved")


def pair_key(state, session_id):
    """<state>-<id> lower-cased; characters outside [a-z0-9._-] become '-'."""
    return re.sub(r"[^a-z0-9._-]", "-", f"{state}-{session_id}".lower())


class ConfigError(SystemExit):
    pass


def load_pairs(config):
    """Every session pair in the config, fully resolved; raises ConfigError on bad input."""
    orgs, defaults = config["orgs"], config["defaults"]
    old = set()
    for st, entry in config["states"].items():
        for kind in ("scraper", "data"):
            if entry["old_repos"].get(kind):  # a history state's scraper may be gone (renamed to a pair's)
                old.add(entry["old_repos"][kind].lower())
    pairs, seen = [], set()
    for st, entry in config["states"].items():
        for sess in entry.get("sessions") or []:
            sid = str(sess["id"])
            where = f"{st} {sid}"
            if not SESSION_ID.match(sid):
                raise ConfigError(f"❌ {where}: session id has characters a repo name can't hold")
            unknown = set(sess) - OVERRIDABLE - {"id", "schedule", "seed", "patch"}
            if unknown:
                raise ConfigError(f"❌ {where}: unknown session fields {sorted(unknown)}")
            s = {**defaults, **{k: v for k, v in entry.items() if k in OVERRIDABLE},
                 **{k: v for k, v in sess.items() if k in OVERRIDABLE}}
            # A state's local_reason is for its sessions on Ida. A session that sets its own runner off Ida, or
            # has a patch (going back), doesn't inherit it: e.g. FL 2027 trying GitHub's runner again.
            if "local_reason" not in sess and ("patch" in sess or ("runner" in sess and s["runner"] != "self-hosted")):
                s.pop("local_reason", None)
            if "local_reason" in s and not str(s["local_reason"] or "").strip():
                raise ConfigError(f"❌ {where}: local_reason is empty (leave it out instead)")
            # These reach render.py's sed; a line break there empties the rendered files.
            for k in ("docker_image", "toolkit_branch", "scrapers"):
                if re.search(r"[\r\n]", str(s.get(k, ""))):
                    raise ConfigError(f"❌ {where}: {k} has a line break")
            schedule = sess.get("schedule", entry.get("scrape_cron"))
            if schedule != "manual" and not (schedule and CRON.match(str(schedule))):
                raise ConfigError(f"❌ {where}: schedule must be a 5-field cron or 'manual'")
            if not SCRAPERS.match(str(s["scrapers"])):
                raise ConfigError(f"❌ {where}: scrapers must be space-separated scraper names")
            if s["runner"] not in RUNNERS:
                raise ConfigError(f"❌ {where}: runner must be one of {sorted(RUNNERS)}")
            patch = check_patch(where, sess.get("patch"), s["docker_image"], defaults["docker_image"])
            if str(s["docker_image"]).startswith("ghcr.io/") and not patch:
                raise ConfigError(f"❌ {where}: docker_image {s['docker_image']} is on ghcr.io but the session has no "
                                  f"patch entry; our images run only with one (README.md, \"Patched and local scrapers\")")
            # Two kinds of scrapers on Ida, kept apart: staying local for good (local_reason), and our
            # patched ones going back to GitHub (patch). Every Ida session says which it is.
            if s["runner"] == "self-hosted" and not (s.get("local_reason") or patch):
                raise ConfigError(f"❌ {where}: runner self-hosted needs a local_reason (why it stays on Ida) "
                                  f"or a patch (our fix, going back)")
            if s.get("local_reason") and s["runner"] != "self-hosted":
                raise ConfigError(f"❌ {where}: local_reason is set but the runner is {s['runner']}, not self-hosted")
            key = pair_key(st, sid)
            scraper_full, data_full = f"{orgs['scraper']}/{key}-scraper", f"{orgs['data']}/{key}"
            for full in (scraper_full, data_full):
                if full.lower() in old:
                    raise ConfigError(f"❌ {where}: {full} is an old repo; the tool never writes to those")
                if full.lower() in seen:
                    raise ConfigError(f"❌ {where}: {full} is generated twice")
                seen.add(full.lower())
            pairs.append({
                "key": key, "state": st, "session": sid, "name": entry["name"],
                "schedule": schedule, "settings": s,
                "repo_secrets": entry.get("repo_secrets") or [],
                # seed: true = start the data repo from this session's folder in the state's
                # old data repo (history), so its bills and logs (first_seen) carry on.
                "seed_from": entry["old_repos"]["data"] if sess.get("seed") else None,
                "patch": patch,
                "scraper_full": scraper_full, "data_full": data_full, "data_org": orgs["data"],
            })
    return pairs, old


def check_patch(where, patch, image, default_image):
    """A session's `patch:` entry, checked; None without one. Raises ConfigError on a bad one."""
    if patch is None:
        return None
    if not isinstance(patch, dict):
        raise ConfigError(f"❌ {where}: patch must be a mapping")
    for k, v in patch.items():  # as the schema: text only (an unquoted date reads as a date, 1234567 as a number)
        if v is not None and not isinstance(v, str):
            raise ConfigError(f"❌ {where}: patch {k} must be quoted text, not {v!r}")
    # An empty value counts as missing (`fixes:` alone reads as None, and would be published as "None.").
    p = {k: " ".join(v.split()) for k, v in patch.items() if v is not None and v.strip()}
    unknown, missing = set(patch) - PATCH_FIELDS, PATCH_REQUIRED - set(p)
    if unknown or missing:
        raise ConfigError(f"❌ {where}: patch has unknown fields {sorted(unknown)} / lacks {sorted(missing)}")
    stage = p["stage"]
    if stage not in PATCH_STAGES:
        raise ConfigError(f"❌ {where}: patch stage must be one of {list(PATCH_STAGES)}")
    if stage in ("upstream", "watching", "back") and "our_issue" not in p:
        raise ConfigError(f"❌ {where}: patch stage {stage} needs our_issue (our own issue comes first)")
    if stage in ("watching", "back") and "our_pr" not in p:
        raise ConfigError(f"❌ {where}: patch stage {stage} needs our_pr")
    given = [k for k in PATCH_CHECKED if k in p]
    if given and len(given) < len(PATCH_CHECKED):
        raise ConfigError(f"❌ {where}: patch {', '.join(given)} needs all of {', '.join(PATCH_CHECKED)}")
    if given and stage == "test":
        raise ConfigError(f"❌ {where}: patch stage test can't be checked (that needs runs in the live pipeline)")
    checks = (("fork_branch", FORK_BRANCH, "owner/repo:branch"), ("fix_commit", COMMIT, "a commit (7-40 hex)"),
              ("base_upstream", COMMIT, "a commit (7-40 hex)"),
              ("since", DATE, "YYYY-MM-DD"), ("our_issue", GITHUB_REF, "owner/repo#number"),
              ("our_pr", GITHUB_REF, "owner/repo#number"), ("checked", DATE, "YYYY-MM-DD"),
              ("checked_commit", COMMIT, "a commit (7-40 hex)"))
    for key, pattern, form in checks:
        if key in p and not pattern.fullmatch(p[key]):
            raise ConfigError(f"❌ {where}: patch {key} must be {form}, not {p[key]!r}")
    for key in ("since", "checked"):  # the pattern lets 2026-12-32 through; the auditor counts days from since
        try:
            if key in p:
                datetime.date.fromisoformat(p[key])
        except ValueError:
            raise ConfigError(f"❌ {where}: patch {key} {p[key]!r} isn't a real date") from None
    # Published from our image only in the middle stages: in test nothing is published (the fix runs on Ida
    # by hand), and back means the default image again.
    if stage in PATCH_ON_OUR_IMAGE and not PINNED.fullmatch(str(image)):
        raise ConfigError(f"❌ {where}: patch stage {stage} runs our image, pinned by digest "
                          f"({OUR_PACKAGE}@sha256:<64 hex>), not {image!r}")
    if stage not in PATCH_ON_OUR_IMAGE and image != default_image:
        raise ConfigError(f"❌ {where}: patch stage {stage} runs the default image ({default_image}), not {image}")
    return p


def patch_notice(pair):
    """The data repo README's section on our fix, from the session's patch entry; "" when it runs
    OpenStates' own image. The repo's PROVENANCE.md (written by hand when the stage moves to
    running-patched) holds the sources, dates and known gaps."""
    p = pair["patch"]
    if not p or p["stage"] not in PATCH_ON_OUR_IMAGE:
        return ""
    fork, branch = FORK_BRANCH.fullmatch(p["fork_branch"]).groups()
    base, fix = p["base_upstream"], p["fix_commit"]
    links = []
    for key, what, kind in (("our_issue", "issue", "issues"), ("our_pr", "pull request", "pull")):
        if key in p:
            repo, number = GITHUB_REF.fullmatch(p[key]).groups()
            links.append(f"{what} [{p[key]}](https://github.com/{repo}/{kind}/{number})")
    fixes = p["fixes"]
    fixes = fixes[0].upper() + fixes[1:] + ("" if fixes[-1] in ".!?" else ".")
    return (
        "## Where this data comes from\n\n"
        "**This session runs govbot's fix of the OpenStates scraper**, not OpenStates' own image, until "
        "OpenStates releases the fix.\n\n"
        f"- **The fix:** {fixes}\n"
        f"- **Its code:** [`{fork}` commit `{fix[:9]}`](https://github.com/{fork}/commit/{fix}) on branch "
        f"[`{branch}`](https://github.com/{fork}/tree/{branch}), built on "
        f"OpenStates' [`{base[:9]}`](https://github.com/openstates/openstates-scrapers/commit/{base}).\n"
        f"- **The image:** `{pair['settings']['docker_image']}`\n"
        f"- **At OpenStates:** {', '.join(links) if links else 'not sent yet'}. This session goes back to "
        "OpenStates' own image once the fix is merged and released.\n\n"
        "Sources, dates and known gaps: [PROVENANCE.md](PROVENANCE.md).")


def provenance_warning(pair, gh=None):
    """A warning when the README's notice links a PROVENANCE.md the data repo doesn't have; None otherwise.
    Only a warning: the file is written by hand (README.md, "Patched and local scrapers")."""
    if not patch_notice(pair):
        return None
    path = f"repos/{pair['data_full']}/contents/PROVENANCE.md"
    r = (gh or (lambda args: subprocess.run(["gh", "api", *args], capture_output=True, text=True)))([path, "--silent"])
    if r.returncode == 0:
        return None
    if "404" in (r.stderr or "") + (r.stdout or ""):
        return (f"  ⚠️  {pair['data_full']} has no PROVENANCE.md: its README's notice links one. Write it "
                f"(sources, dates, known gaps) before or right after this apply.")
    return f"  ⚠️  couldn't check {pair['data_full']}'s PROVENANCE.md ({(r.stderr or '').strip()[-200:]})"


def render_pair(pair, out_dir):
    """Render both repos of a pair into out_dir/<owner>/<repo>/; returns {full name: folder}."""
    s = pair["settings"]
    runner, force = RUNNERS[s["runner"]]
    extract_runner = RUNNERS[s.get("extract_runner", "github")][0]
    manual = pair["schedule"] == "manual"
    extra = [
        f"name={pair['name']} ({pair['session']})",
        f"label={pair['state']} {pair['session']}",
        f"scrape_session={pair['session']}",
        f"scrapers={'' if s['scrapers'] == 'bills' else s['scrapers']}",
        f"scrape_cron={'' if manual else pair['schedule']}",
        f"scrape_timeout_minutes={s['scrape_timeout_minutes']}",
        f"data_org={pair['data_org']}",
        f"data_repo={pair['key']}",
        f"scraper_repo={pair['scraper_full']}",
        "config_file=jurisdictions.yml",
        "config_tool=jurisdictions.py",
    ]
    plan = [
        (pair["scraper_full"], "openstates-scrape-paused" if manual else "openstates-scrape", runner),
        (pair["data_full"], "openstates-to-ocd-files", extract_runner),
    ]
    out = {}
    for full, template, run_on in plan:
        folder = Path(out_dir) / full
        if folder.exists():
            shutil.rmtree(folder)
        tdir = HERE / "templates" / template
        for src in sorted(p for p in tdir.rglob("*") if p.is_file() and not p.name.startswith(".")):
            dest = folder / src.relative_to(tdir)
            if dest.suffix == ".j2":
                dest = dest.with_suffix("")
            with contextlib.redirect_stdout(io.StringIO()):
                render_mod.render_template(str(src), str(dest), pair["state"], s["toolkit_branch"],
                                           "true", run_on, force, s["docker_image"], extra,
                                           MARKER_OPEN, MARKER_CLOSE)
            if src.stat().st_size and not (dest.is_file() and dest.stat().st_size):
                # render.py's sed fails without raising; never let apply push an empty file
                raise ConfigError(f"❌ {pair['key']}: {dest.name} rendered empty from {src.relative_to(HERE)}")
        readme = folder / "README.md"
        if readme.is_file() and PATCH_NOTICE in readme.read_text():
            # Multi-line, so filled here rather than by render.py's sed; without a patch, the marker
            # line and the blank line after it go, leaving the README as it was before patches.
            notice = patch_notice(pair)
            text = readme.read_text()
            readme.write_text(text.replace(PATCH_NOTICE + "\n\n", notice + "\n\n" if notice else ""))
        leftover = [str(p) for p in folder.rglob("*") if p.is_file() and MARKER_OPEN in p.read_text()]
        if leftover:
            raise ConfigError(f"❌ unrendered template markers in {leftover}")
        out[full] = folder
    return out


# main's layout marker (actions/extract/utils/files_branch.py MARKER): every data repo is created fresh, so its
# first commit has it, before any data; without it extract refuses the repo (the old layout is retired).
LAYOUT_MARKER = ".windycivi/layout"
LAYOUT = "two_branch\n"


def layout_warning(pair, gh=None):
    """A warning when the pair's data repo, which exists, has no layout marker on main (extract then refuses
    to run: the old layout is retired); None when it has it. Called only for a repo that exists."""
    path = f"repos/{pair['data_full']}/contents/{LAYOUT_MARKER}"
    r = (gh or (lambda args: subprocess.run(["gh", "api", *args], capture_output=True, text=True)))(
        [path, "-H", "Accept: application/vnd.github.raw"])
    if r.returncode == 0:
        if r.stdout.strip() == LAYOUT.strip():
            return None
        return f"  ⚠️  {pair['data_full']}'s {LAYOUT_MARKER} says {r.stdout.strip()[:40]!r}, not two_branch"
    if "HTTP 404" in (r.stderr or ""):  # as moved.py reads a 404
        return (f"  ⚠️  {pair['data_full']} has no {LAYOUT_MARKER}: extract refuses it (the old layout is "
                f"retired). Don't apply over it until it's made fresh.")
    return f"  ⚠️  couldn't check {pair['data_full']}'s {LAYOUT_MARKER} ({(r.stderr or '').strip()[-200:]})"


# A new pair's first scrape is started by apply, not left to the cron: a first night left to the cron broke in
# three places (text extraction and its restart job red on an empty data repo, format reading a scrape still in
# progress); hand-started first runs avoided all three (Pipeline, design B, 2027-01-02). Tamara: a run apply
# starts counts.
FIRST_SCRAPE_WORKFLOW = "openstates-scrape.yml"
DISPATCH_TRIES, DISPATCH_WAIT = 5, 3  # a workflow pushed seconds ago can take a moment to register


def start_first_scrape(pair, gh=None, tries=DISPATCH_TRIES, wait=DISPATCH_WAIT, sleep=time.sleep):
    """Start the new scraper repo's first scrape: one workflow_dispatch of openstates-scrape.yml on main with its
    default inputs, so the session comes from the workflow. Tried `tries` times, `wait` s apart. True when
    started. A failure only warns, with how to start it by hand: the repos are already made."""
    full = pair["scraper_full"]
    gh = gh or (lambda args: subprocess.run(["gh", "api", *args], capture_output=True, text=True))
    path = f"repos/{full}/actions/workflows/{FIRST_SCRAPE_WORKFLOW}/dispatches"
    err = ""
    for i in range(1, tries + 1):
        r = gh(["-X", "POST", path, "-f", "ref=main"])
        if r.returncode == 0:
            print(f"  ▶️  started first scrape on {full}: https://github.com/{full}/actions/workflows/"
                  f"{FIRST_SCRAPE_WORKFLOW}")
            return True
        err = " ".join(((r.stderr or "") + " " + (r.stdout or "")).split())
        if i < tries:
            print(f"  … try {i} of {tries} to start the first scrape on {full} failed ({err[-200:]}); "
                  f"trying again in {wait} s")
            sleep(wait)
    print(f"  ⚠️  couldn't start the first scrape on {full} ({err[-200:]}). The repos are made; start it by "
          f"hand: gh workflow run {FIRST_SCRAPE_WORKFLOW} -R {full} --ref main")
    return False


def run(cmd, cwd=None, input=None):
    """Run a command (a list, never a shell string); raise on failure."""
    return subprocess.run(cmd, cwd=cwd, check=True, capture_output=True, text=True,
                          input=input).stdout


def check_target(full, old):
    """Refuse to write anywhere but a generated pair."""
    if full.lower() in old:
        raise SystemExit(f"❌ {full} is an old repo (history or manual); refusing to write to it")


def create_repo(full, folder, old, description, gh_run=None, data=False):
    """Create `full` (only after a confirmed 404) and push its rendered files. A data repo (`data`) gets main's
    layout marker in that first commit, before any data, as seed does (12-30: 9 repos made without it); see
    push_files."""
    check_target(full, old)
    reason = moved_mod.refuse_to_create(full, gh_run=gh_run)
    if reason:
        print(f"  ❌ not creating {full}: {reason}")
        return False
    run(["gh", "repo", "create", full, "--public", "--description", description])
    push_files(full, folder, "Initial files from jurisdictions.yml", data=data)
    print(f"  ✅ created {full}")
    return True


def update_repo(full, folder, old, gh_run=None, data=False):
    check_target(full, old)
    status, detail = moved_mod.repo_status(full, gh_run)
    if status != "exists":
        print(f"  ❌ not updating {full}: GitHub says {status} {detail}".rstrip())
        return False
    push_files(full, folder, "chore: update workflow files from jurisdictions.yml", data=data)
    return True


def push_files(full, folder, message, data=False):
    """Copy the rendered files into the repo; .github/ is replaced as a whole. A data repo (`data`) with no
    commits yet gets main's layout marker in its first commit: right after `gh repo create`, or on the next
    apply's update when that first push failed. A repo with commits never gets one here, so an existing
    repo's layout never changes on apply (`plan` warns about one without it)."""
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp) / "repo"
        run(["git", "clone", "--depth", "1", "--quiet", f"{GITHUB}/{full}.git", str(repo)])
        empty = subprocess.run(["git", "rev-parse", "--verify", "--quiet", "HEAD"], cwd=repo,
                               capture_output=True).returncode != 0
        if empty:
            message = "Initial files from jurisdictions.yml"
        if (repo / ".github").exists():
            shutil.rmtree(repo / ".github")
        for src in folder.rglob("*"):
            if src.is_file():
                dest = repo / src.relative_to(folder)
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dest)
        if data and empty:
            (repo / LAYOUT_MARKER).parent.mkdir(parents=True, exist_ok=True)
            (repo / LAYOUT_MARKER).write_text(LAYOUT)
        run(["git", "add", "-A"], cwd=repo)
        if subprocess.run(["git", "diff", "--cached", "--quiet"], cwd=repo).returncode == 0:
            print(f"  ℹ️  {full}: no changes")
            return
        run(["git", "-c", "user.name=github-actions[bot]",
             "-c", "user.email=github-actions[bot]@users.noreply.github.com",
             "commit", "-q", "-m", message], cwd=repo)
        run(["git", "push", "-q", "origin", "HEAD:main"], cwd=repo)
        print(f"  ✅ pushed {full}")


SEED_BATCH = 5000  # blobs per fetch request when seeding
# Most bytes of bill files per seed push. GitHub refuses a push over 2 GB; MA 194th's folder is
# 28.4 GB (11,137 bill PDFs), so a big seed goes in parts, each well under that.
SEED_PUSH_BYTES = 1_000_000_000
SEED_PART = "Seed part "  # subject prefix of a part commit; the last commit is "Seed <rel> from"
# A seeded repo is a fresh one (briefs/fresh-repos.md): the originals go in its refs/govbot/files, through the
# same blobless view govbot extract uses, and main gets each bill's substance.jsonl from the substance builder.
EXTRACT_UTILS = HERE.parent / "extract" / "utils"
SUBSTANCE = HERE.parent / "substance"
SUBSTANCE_PYTHON = os.environ.get("SUBSTANCE_PYTHON") or sys.executable  # needs jsonschema
SEED_FILES_PART = "Seed originals: "  # subject prefix of a files commit


def _files_branch():
    sys.path.insert(0, str(EXTRACT_UTILS))
    import files_branch  # noqa: E402
    return files_branch


def is_original(rel_path):
    """A path under a bill's files/ folder: it belongs in refs/govbot/files, never on main."""
    return re.match(r"^country:us/state:[^/]+/sessions/[^/]+/bills/[^/]+/files/", rel_path) is not None


def seed_substance(pair, src, dst, rel, tmp, raw=None):
    """Every seeded bill's substance.jsonl, built from main's data (dst) and the originals in the source
    checkout (src), written into dst. Stops the seed (nothing pushed yet) when the builder refuses or its
    checks fail, e.g. a session whose settings read an earlier scrape needs that scrape (--raw)."""
    out = Path(tmp) / "substance-out"
    for bill in (src / rel / "bills").glob("*"):  # a bill with no originals: an empty files/ (temporary checkout)
        if (bill / "metadata.json").is_file():
            (bill / "files").mkdir(exist_ok=True)
    r = subprocess.run([SUBSTANCE_PYTHON, "-I", str(SUBSTANCE / "build.py"), pair["state"], "--repo", str(dst),
                        "--out", str(out), "--session", pair["session"], "--originals-on", "files",
                        "--files-root", str(src)] + (["--raw", raw] if raw else []), capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"❌ substance for {rel} failed; nothing was pushed: {r.stderr.strip()[-2000:]}")
    built = 0
    for f in (out / pair["state"] / pair["session"]).glob("*/substance.jsonl"):
        shutil.copyfile(f, dst / rel / "bills" / f.parent.name / "substance.jsonl")
        built += 1
    print(f"  … substance.jsonl built for {built} bills ({r.stdout.strip().splitlines()[-1][:120] if r.stdout.strip() else ''})")
    return built


def seed_files(target, src, dst, rel, tmp):
    """The source's originals into the target's refs/govbot/files, in parts under SEED_PUSH_BYTES, each a commit
    pushed before the next. Only new files are recorded, so running again after a failed part goes on from
    there. Returns the number of originals and of pushes."""
    fb = _files_branch()
    view = fb.FilesView.open(Path(tmp) / "files-view", f"{GITHUB}/{target}.git")
    view.g("config", "http.postBuffer", "2147483648")  # as commit_and_push: big parts
    sys.path.insert(0, str(SUBSTANCE))
    import lean  # noqa: E402
    head = (dst / "README.md").read_text(encoding="utf-8") if (dst / "README.md").exists() else ""
    m = re.match(r"# (.+)\n", head)
    title = m.group(1) if m else target
    bills = sorted(p for p in (src / rel / "bills").glob("*") if (p / "files").is_dir())
    readme = lean.files_readme(title, target, f"{rel}/bills", any((b / "files" / "documents").is_dir() for b in bills))
    originals, size, first, name, pushes = 0, 0, None, None, 0
    def push(last):
        nonlocal size, first, pushes
        if view.pending:
            view.commit(f"{SEED_FILES_PART}{rel}, bills {first} to {last}\n", readme=None if view.tip else readme)
            view.push()
            pushes += 1
            print(f"  … pushed originals of bills {first} to {last} to files")
        size, first = 0, None
    for bill in bills:
        name = bill.name
        found = [f for f in (bill / "files").rglob("*") if f.is_file()]
        originals += len(found)
        new = view.record(f"{rel}/bills/{bill.name}", bill / "files")
        if new:
            first = first or bill.name
            size += sum((src / p).stat().st_size for p in new)
        if size >= SEED_PUSH_BYTES:
            push(bill.name)
    push(name)
    return originals, pushes


def stopped_seed(target, tmp):
    """The folder is there without SEED.md. If main's history has a seed part, a seed stopped and something
    committed after it (a scrape, or extract between two parts): `seed` can't finish it, and saying "already
    has it" would leave bills missing with no error. Stops with how to finish; otherwise returns."""
    hist = Path(tmp) / "history.git"  # commits only, no trees or files: main's whole history is small
    run(["git", "clone", "--quiet", "--bare", "--filter=tree:0", "--single-branch", "--branch", "main",
         f"{GITHUB}/{target}.git", str(hist)])
    log = [row.split(" ", 1) for row in run(["git", "log", "--format=%H %s", "main"], cwd=hist).splitlines()]
    after = next((i for i, (_, subject) in enumerate(log) if subject.startswith(SEED_PART)), None)
    if after is None:
        return
    sha, subject = log[after]
    raise SystemExit(
        f"❌ {target}: a seed stopped after \"{subject}\" ({sha[:8]}) and {after} commit(s) came after it, so it "
        f"never finished (no SEED.md; the later parts' bills are missing). seed finishes only from a main whose "
        f"newest commit is that part: stop the pair's workflows, put main back to {sha[:8]} (a force-push, "
        f"needs the repo owners' OK), and run seed again. The commits after it are redone by the next scrape "
        f"and extract.")


def seed_data_repo(pair, old, now=None, raw=None):
    """Copy the session's folder from the state's old data repo into the pair's data repo, as a fresh repo:
    the bills' data and each bill's substance.jsonl on main, their originals (files/) in refs/govbot/files.

    Writes only to the pair's data repo (refused if it is an old repo), only while that
    session folder isn't there yet, and adds SEED.md with the source repo and commit. The
    old repo is only read (a sparse, blob-filtered clone of that one folder).

    Order: substance.jsonl is built first (nothing is pushed if that fails), then the originals go to
    `files` (seed_files), then main. No original is ever staged on main.

    A folder over SEED_PUSH_BYTES is pushed in parts (whole bill folders, one commit and
    push each), then a last commit with the rest and SEED.md. If a part's push fails, run
    `seed` again: a repo whose newest commit is a seed part is finished, never a repo that
    has anything else in that folder.
    """
    target, source = pair["data_full"], pair["seed_from"]
    check_target(target, old)
    rel = f"country:us/state:{pair['state']}/sessions/{pair['session']}"
    with tempfile.TemporaryDirectory() as tmp:
        src, dst = Path(tmp) / "src", Path(tmp) / "dst"
        run(["git", "clone", "--quiet", "--depth", "1", "--filter=blob:none", "--no-checkout",
             f"{GITHUB}/{source}.git", str(src)])
        # Fetch the folder's files in batches before the checkout: left to itself, git
        # fetches a blob-filtered clone's files one request each (12,800 IL bills took 7 h
        # and were half done), and GitHub refuses one request for all 64,000 (HTTP 400).
        # No auto gc either: it repacked between those fetches.
        run(["git", "config", "gc.auto", "0"], cwd=src)
        blobs = run(["git", "ls-tree", "-r", "--object-only", "HEAD", "--", rel], cwd=src).split()
        for i in range(0, len(blobs), SEED_BATCH):
            run(["git", "-c", "fetch.negotiationAlgorithm=noop", "fetch", "--quiet", "origin",
                 "--no-tags", "--no-write-fetch-head", "--recurse-submodules=no",
                 "--filter=blob:none", "--stdin"], cwd=src,
                input="\n".join(blobs[i:i + SEED_BATCH]) + "\n")
        run(["git", "sparse-checkout", "set", "--no-cone", f"/{rel}/"], cwd=src)
        run(["git", "checkout", "--quiet"], cwd=src)
        sha = run(["git", "rev-parse", "HEAD"], cwd=src).strip()
        if not (src / rel).is_dir():
            raise SystemExit(f"❌ {source} has no {rel} to seed from")
        if run(["git", "ls-remote", "origin", "refs/govbot/files", "refs/heads/files"], cwd=src).strip():
            raise SystemExit(f"❌ {source} keeps its originals off main (refs/govbot/files or a files branch): "
                             "seeding from it isn't supported")
        run(["git", "clone", "--quiet", "--depth", "1", f"{GITHUB}/{target}.git", str(dst)])
        last = run(["git", "log", "-1", "--format=%s"], cwd=dst).strip()
        resume = last.startswith(SEED_PART) and not (dst / "SEED.md").exists()
        if (dst / rel).exists() and not resume:
            if not (dst / "SEED.md").exists():
                stopped_seed(target, tmp)
            print(f"  ℹ️  {target} already has {rel}: not seeding again")
            return False
        if resume:
            print(f"  ↻ {target}: finishing a seed stopped after \"{last}\"")
            on_main = [p for p in run(["git", "ls-tree", "-r", "--name-only", "HEAD", "--", rel], cwd=dst).split("\n")
                       if is_original(p)]
            if on_main:
                raise SystemExit(f"❌ {target}: an earlier seed put originals on main ({on_main[0]}, ...); "
                                 "finish or undo it by hand")
            shutil.rmtree(dst / rel)  # relinked from the source below; unchanged files stay unchanged
        # Hard links, not copies: same folder, and MA's 28 GB would otherwise be on disk twice. main gets no
        # original: each bill's files/ stays in the source checkout and goes to refs/govbot/files.
        no_originals = lambda folder, names: {"files"} & set(names) if Path(folder).parent.name == "bills" else set()
        shutil.copytree(src / rel, dst / rel, copy_function=os.link, ignore=no_originals)
        copied = sum(1 for f in (dst / rel).rglob("*") if f.is_file())  # before the builder writes substance.jsonl
        # 1. substance first: if it fails, nothing is pushed anywhere
        built = seed_substance(pair, src, dst, rel, tmp, raw=raw)
        # 2. the originals, on files, before main points at them
        originals, pushes = seed_files(target, src, dst, rel, tmp)
        # 3. main's layout marker, before any of the session's data: an extract run between two parts then
        # works in two-branch mode (or refuses), never puts originals on main
        # (create_repo already wrote it in a repo made since 12-31; then there's no commit here)
        marker = dst / LAYOUT_MARKER
        if not marker.exists() or marker.read_text().strip() != LAYOUT.strip():
            marker.parent.mkdir(exist_ok=True)
            marker.write_text(LAYOUT)
            run(["git", "add", LAYOUT_MARKER], cwd=dst)
            commit_and_push(dst, "Fresh repo: originals in refs/govbot/files, never on main (.windycivi/layout)")
            pushes += 1
        parts, part, size = [], [], 0
        for bill in sorted(p for p in (dst / rel / "bills").glob("*") if p.is_dir()):
            part.append(bill)
            size += sum(f.stat().st_size for f in bill.rglob("*") if f.is_file())
            if size >= SEED_PUSH_BYTES:
                parts.append(part); part, size = [], 0
        # With parts, every bill folder goes in a part commit; the last commit adds the rest
        # (session-level files) and SEED.md. A seed under SEED_PUSH_BYTES stays one commit.
        if parts and part:
            parts.append(part)
        bills = sum(1 for _ in (dst / rel / "bills").glob("*/metadata.json"))
        when = now or datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%d")
        (dst / "SEED.md").write_text(
            f"# Seeded from history\n\n"
            f"`{rel}/` ({bills} bills, {copied} files) was copied unchanged on {when} from\n"
            f"[`{source}`](https://github.com/{source}) at commit\n"
            f"[`{sha}`](https://github.com/{source}/tree/{sha}), so this session's bills and\n"
            f"their action and vote logs (with their `first_seen` dates) carry on here. Everything\n"
            f"after that commit comes from this pair's own scraper. The full earlier git history\n"
            f"stays in `{source}`.\n\n"
            f"Its originals ({originals} files: the documents as the state sent them, and the text read from\n"
            f"them) are in `refs/govbot/files` at the same paths, never on `main`; it isn't a branch, so a\n"
            f"clone doesn't download them (`git fetch --depth 1 origin refs/govbot/files:refs/govbot/files`\n"
            f"does). Each bill's\n"
            f"`substance.jsonl` ({built} bills) was built from them by govbot's substance builder: those files\n"
            f"are new here, not copied.\n")
        def staged_originals():
            staged = [p for p in run(["git", "diff", "--cached", "--name-only"], cwd=dst).split("\n") if is_original(p)]
            if staged:
                raise SystemExit(f"❌ {target}: an original was staged for main ({staged[0]}); nothing pushed")
        for i, folders in enumerate(parts, 1):
            names = [str(f.relative_to(dst)) for f in folders]
            run(["git", "add", "-A", "--pathspec-from-file=-"], cwd=dst, input="\n".join(names) + "\n")
            staged_originals()
            if not run(["git", "diff", "--cached", "--name-only"], cwd=dst).strip():
                continue  # pushed before a resume
            commit_and_push(dst, f"{SEED_PART}{i}/{len(parts)}: {rel} ({len(folders)} bills, "
                                 f"{names[0].rsplit('/', 1)[-1]} to {names[-1].rsplit('/', 1)[-1]}) "
                                 f"from {source}@{sha[:8]}")
            print(f"  … pushed part {i}/{len(parts)}")
            pushes += 1
        run(["git", "add", "-A"], cwd=dst)
        staged_originals()
        commit_and_push(dst, f"Seed {rel} from {source}@{sha[:8]}")
        pushes += 1
        print(f"  ✅ seeded {target}: {bills} bills from {source}@{sha[:8]} in {pushes} pushes this run "
              f"(files and main)")
        return True


def commit_and_push(repo, message):
    run(["git", "-c", "user.name=github-actions[bot]",
         "-c", "user.email=github-actions[bot]@users.noreply.github.com",
         "commit", "-q", "-m", message], cwd=repo)
    # A 2 GB buffer: NC 2025's seed (with its 6,191 bill PDFs) is bigger than 500 MB, and
    # GitHub answered the larger push HTTP 400.
    run(["git", "-c", "http.postBuffer=2147483648", "push", "-q", "origin", "HEAD:main"], cwd=repo)


WANTED = re.compile(
    r"^\s*(name: (OpenStates Scrape|Format Data|Text Extraction)|- cron:|STATE_CODE:|SCRAPER_REPO:|"
    r"session: \$|scrapers:|owner:|repositories:|gh api \"repos/.*dispatches|workflows: \[|"
    r"timeout-minutes:|uses: chihacknight)")


def describe(folder):
    for wf in sorted((folder / ".github" / "workflows").glob("*.yml")):
        text = wf.read_text()
        yield wf.name, [l.strip() for l in text.splitlines() if WANTED.match(l)], \
            sorted(set(re.findall(r"secrets\.([A-Z_]+)", text)))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("command", choices=["plan", "render", "apply", "seed"])
    ap.add_argument("-c", "--config", default=str(CONFIG))
    ap.add_argument("-o", "--out", default=str(HERE / "generated" / "jurisdictions"))
    ap.add_argument("--session", action="append", default=[], help="pair key, e.g. tx-90r")
    ap.add_argument("--raw", help="seed: the folder of raw scrape repos, for a session whose substance settings "
                                  "read an earlier scrape (actions/substance/states.json earlier_scrape)")
    args = ap.parse_args(argv)

    config = yaml.safe_load(Path(args.config).read_text())
    pairs, old = load_pairs(config)
    if args.session:
        unknown = set(args.session) - {p["key"] for p in pairs}
        if unknown:
            raise SystemExit(f"❌ no such session pair: {sorted(unknown)}")
        pairs = [p for p in pairs if p["key"] in args.session]
    elif args.command in ("apply", "seed"):
        raise SystemExit(f"❌ {args.command} needs --session for each pair")

    for pair in pairs:
        rendered = render_pair(pair, args.out)
        print(f"\n═══ {pair['key']}: {pair['name']}, session {pair['session']}")
        if args.command == "render":
            for full, folder in rendered.items():
                print(f"  {full}: {folder}")
            continue
        if args.command in ("plan", "apply"):
            warning = provenance_warning(pair)
            if warning:
                print(warning)
        if args.command == "seed":
            if not pair["seed_from"]:
                raise SystemExit(f"❌ {pair['key']} has no `seed: true` in jurisdictions.yml")
            seed_data_repo(pair, old, raw=args.raw)
            continue
        statuses, ok = {}, {}  # ok: created, or updated, in this run
        for full, folder in rendered.items():
            status, detail = moved_mod.repo_status(full)
            statuses[full] = status
            # only a data repo that exists: a contents 404 can't tell a missing marker from a missing repo
            warning = layout_warning(pair) if status == "exists" and full == pair["data_full"] else None
            if warning:
                print(warning)
            if args.command == "plan":
                if status == "missing":
                    what = "name free (404) → would create, public"
                elif status == "exists":
                    what = "exists → would update .github/ and README"
                else:
                    what = f"would NOT touch: {status} {detail}"
                print(f"\n  {full}  [{what}]")
                for name, lines, secrets in describe(folder):
                    print(f"    {name}:")
                    for line in lines:
                        print(f"      {line}")
                    print(f"      secrets: {', '.join(secrets)}")
            else:
                desc = f"🏛️ {pair['name']}, session {pair['session']}"
                if status == "missing":
                    created = ok[full] = create_repo(full, folder, old, desc, data=full == pair["data_full"])
                    # Seed only a data repo this run just created: never re-seed a live one.
                    if created and full == pair["data_full"] and pair["seed_from"]:
                        seed_data_repo(pair, old, raw=args.raw)
                else:
                    ok[full] = update_repo(full, folder, old, data=full == pair["data_full"])
        # The first scrape: only for a scraper repo this run created (and pushed its workflow to), after the data
        # repo (and its seed) is done, so the scrape's format has somewhere to go. Never on an update, never for a
        # manual pair, and never before a secret set by hand is there (ny-2027-2028, 01-02: its key went in first).
        scraper, data = pair["scraper_full"], pair["data_full"]
        by_hand = f"gh workflow run {FIRST_SCRAPE_WORKFLOW} -R {scraper} --ref main"
        secrets = ", ".join(pair["repo_secrets"])
        manual = pair["schedule"] == "manual"
        scraper_new, data_new = statuses.get(scraper) == "missing", statuses.get(data) == "missing"
        hand_start = f"set {secrets} on {scraper} by hand first, then: {by_hand}" if secrets else \
            f"start it by hand: {by_hand}"
        if args.command == "plan":
            if scraper_new and manual:
                print("\n  on creation: no first scrape (schedule: manual)")
            elif scraper_new and secrets:
                print(f"\n  on creation: no first scrape until {secrets} are set by hand on {scraper}; then: {by_hand}")
            elif scraper_new:
                print(f"\n  on creation: would start first scrape on {scraper} ({FIRST_SCRAPE_WORKFLOW}, its default inputs)")
            elif data_new and not manual:
                print(f"\n  on creation of {data}: no first scrape started ({scraper} is already there); "
                      f"{hand_start}")
        if args.command == "apply" and not manual:
            if scraper_new and ok.get(scraper):
                if secrets:
                    print(f"  ⚠️  not starting the first scrape on {scraper}: set {secrets} on it by hand first "
                          f"(gh secret set <NAME> -R {scraper}), then: {by_hand}")
                elif ok.get(data):
                    start_first_scrape(pair)
                else:
                    print(f"  ⚠️  not starting the first scrape on {scraper}: {data} wasn't made or updated. "
                          f"Once it is: {by_hand}")
            elif not scraper_new and data_new and ok.get(data):
                # an earlier apply stopped halfway: the scraper repo is there already (it may have run); never
                # dispatched here
                print(f"  ℹ️  created {data}, but {scraper} was already there, so its first scrape isn't started "
                      f"here. If it hasn't run yet, {hand_start}")
        if args.command == "plan" and pair["seed_from"]:
            print(f"\n  on creation: seed {pair['data_full']} with sessions/{pair['session']} from {pair['seed_from']}")
        if args.command == "plan" and pair["repo_secrets"]:
            print(f"\n  set by hand on {pair['scraper_full']}: {', '.join(pair['repo_secrets'])}")


if __name__ == "__main__":
    main()
