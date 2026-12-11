"""
The guard that stops anything from creating a repo under a name GitHub redirects.

After the 2026-11 repo reorg moved today's repos to `govbot-history` under new names,
GitHub redirects their old addresses (git clone, the API and raw files), but only until a
new repo takes the old name. jurisdictions.py creates a repo only after this module
confirms a 404.
"""

import datetime
import json
import re
import subprocess
from typing import Callable, Optional, Tuple


# (returncode, stdout, stderr) of `gh api repos/<owner>/<name>`; injectable so
# the tests never touch the network.
GhRun = Callable[[str], Tuple[int, str, str]]


def _gh_repo(full_repo: str) -> Tuple[int, str, str]:
    result = subprocess.run(
        ["gh", "api", f"repos/{full_repo}"], capture_output=True, text=True
    )
    return result.returncode, result.stdout, result.stderr


def repo_status(full_repo: str, gh_run: Optional[GhRun] = None) -> Tuple[str, str]:
    """
    What GitHub says about `owner/name`, as (status, detail):

    - ("missing", "")             404: the name is free
    - ("exists", "owner/name")    a repo has this exact name
    - ("redirects", "new/name")   the name redirects to a repo that moved or
                                  was renamed (`gh api` follows the redirect,
                                  so the answer's full_name differs; checked
                                  live 2026-11-27 on chn-openstates-files/...)
    - ("unknown", "<reason>")     anything else (no auth, network, rate limit)
    """
    code, out, err = (gh_run or _gh_repo)(full_repo)
    if code != 0:
        if "HTTP 404" in err or '"status":"404"' in out.replace(" ", ""):
            return "missing", ""
        reason = (err or out).strip().splitlines()
        return "unknown", reason[-1] if reason else f"gh api exited {code}"
    try:
        full_name = json.loads(out)["full_name"]
    except (ValueError, KeyError, TypeError):
        return "unknown", "unreadable answer from gh api"
    if full_name.lower() == full_repo.lower():
        return "exists", full_name
    return "redirects", full_name




def fresh_history_name(full_repo: str, date: str) -> str:
    """Where a live govbot-data repo goes when a fresh repo takes its name (2026-12-10 decision):
    govbot-history/<name>-pre-fresh-<YYYY-MM-DD>, the move's UTC date, like the 07-21
    `-pre-rebuild-` copies, so it never clashes with the history repos already there."""
    owner, name = full_repo.split("/")
    hist = f"govbot-history/{name}-pre-fresh-{date}"
    if owner != "govbot-data" or not is_fresh_history_name(full_repo, hist):
        raise ValueError(f"no fresh-repo history name for {full_repo} on {date!r}")
    return hist


def is_fresh_history_name(full_repo: str, replacing: str) -> bool:
    """True only if `replacing` is govbot-history/<full_repo's name>-pre-fresh-<a real date> and
    `full_repo` is in govbot-data (case ignored, as GitHub does)."""
    owner, _, name = full_repo.partition("/")
    m = re.fullmatch(rf"govbot-history/{re.escape(name)}-pre-fresh-(\d{{4}}-\d{{2}}-\d{{2}})", replacing, re.I)
    if owner.lower() != "govbot-data" or not m:
        return False
    try:
        datetime.date.fromisoformat(m.group(1))
    except ValueError:
        return False
    return True


def refuse_to_create(full_repo: str, gh_run: Optional[GhRun] = None,
                     replacing: Optional[str] = None) -> Optional[str]:
    """
    Why `full_repo` must not be created, or None if it's safe.

    Only a confirmed 404 is safe. A name that redirects is refused, since creating it
    would end the redirect. A name that already exists, or an answer we can't read, is
    refused too: we can't confirm the name is free.

    `replacing` is the one exception: a fresh govbot-data repo taking the name of the repo
    it replaces, which moved to govbot-history as `<name>-pre-fresh-<date>`. Allowed only
    when the name redirects to exactly that repo; ending that redirect is the decision.
    """
    status, detail = repo_status(full_repo, gh_run)
    if status == "missing":
        return None
    if status == "redirects" and replacing:
        if is_fresh_history_name(full_repo, replacing) and detail.lower() == replacing.lower():
            return None
        return (
            f"{full_repo} redirects to {detail}, not to the fresh-repo history copy {replacing}: "
            f"not creating it."
        )
    if status == "redirects":
        return (
            f"{full_repo} redirects to {detail}: creating it would end that redirect "
            f"(old clones, links and raw URLs would stop reaching {detail})."
        )
    if status == "exists":
        return f"{full_repo} already exists"
    return f"couldn't confirm {full_repo} is free ({detail})"
