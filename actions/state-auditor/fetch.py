"""Gather one day's facts from GitHub: the only part of the auditor that touches the network.

The output ("facts") is plain JSON, so judge.py can be tested offline on saved facts and a run can be
replayed. Shape:

    {"now": iso, "jurisdictions_error": str|null,
     "repos": [{"name", "state", "session", "kind" (old|pair), "scraper", "data", "schedule" (cron|manual),
                "runner", "seeded", "cron_live": [cron...] | null, "workflow_state": str | null,
                "runs": [run...], "warning_history": {date: entry} | null,
                "new_bills_seen": {date: n} | null, "format_runs": [{created_at, status, conclusion}] | null,
                "vote_key_renames": {"pending": {night: {rule: n}}, "person": {night: {reason: pairs}},
                                     "groups": {night: n}, "largest_group": n, "pairs": n, "done": n, "kept": n,
                                     "manifests": n} | null (see
                                    pending_renames; null: the data repo has no vote_key_renames.jsonl, or a
                                    file couldn't be read),
                "vote_key_returns": {"open": {vote: keys}, "since": night | null, "examples": [{"bill", "old_key",
                                     "new_key", "vote", "night", "nights", ["after_settle"]}] (at most 5), "keys": n,
                                     "returns": n,
                                     "settled": n} | null
                                    (see open_returns; null: no vote_key_returns.jsonl, or a file couldn't be read),
                "set_aside": {"sha", "bytes", "lines": n, "runs": [[route, reason, n], ...] (file order; a line
                              that doesn't read is [null, null, n]), "problems": [[line number, what, position,
                              hash], ...] (at most 100), "problem_count": n} | {"sha", "bytes", "unchanged": true} (the file the last audit
                              read, not read again) | null (see read_set_aside; null: no set-aside file, or a read
                              that failed, named in errors),
                "errors": ["what couldn't be read: why", ...]}]}

    run = {"id", "event", "status", "conclusion", "created_at", "html_url", "started_at", "completed_at",
           "runner_name", "waiting_self_hosted", "summary": {...} | null, "summary_error": str | null,
           "known": bool (already judged: jobs, summary and log not fetched again),
           "failure": {"line", "step", "log_error", "retry", ["no_failed_job"]} for a run that concluded
                      "failure": the last exception line of its failed job's log, the failed step's name, why
                      the log couldn't be read, whether reading it again could work, no_failed_job: true
                      when no job concluded "failure", no_failed_step: true when the failed job has no
                      failed step (its log isn't searched) (absent for other runs; see cause.py),
           "fetch_failed": true when the summary read raised (absent otherwise),
           "jobs_failed": true when the jobs read raised: runner and times unknown (absent otherwise),
           "data_bills_before": bill folders in the data repo just before a manual run of a pair (its "before":
                      the summary's counts the scraper repo's last commit, which a seeded or caught-up data repo
                      doesn't match); null when it couldn't be read whole (absent for other runs)}

Only the scraper repos' public files and run history are read; nothing is written anywhere.
"""
import base64
import datetime as dt
import hashlib
from collections import Counter, defaultdict
import functools
import importlib.util
import json
import re
import urllib.parse
from pathlib import Path

import yaml

import cause
from github_api import ApiError

HERE = Path(__file__).resolve().parent
WORKFLOW = "openstates-scrape.yml"
CRON_LINE = re.compile(r"""^\s*-?\s*cron:\s*["']?([^"'#\n]+?)["']?\s*(#.*)?$""", re.M)


def patch_fetched():
    """The stages published from our image (pipeline-manager's PATCH_ON_OUR_IMAGE): the ones whose facts are read."""
    return _jurisdictions_module().PATCH_ON_OUR_IMAGE


@functools.lru_cache(maxsize=1)
def _jurisdictions_module():
    """pipeline-manager's own loader, so the repo-naming rule exists once (load_pairs)."""
    path = HERE.parent / "pipeline-manager" / "jurisdictions.py"
    spec = importlib.util.spec_from_file_location("jurisdictions", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def repos_from_jurisdictions(text):
    """The scraper repos expected to run: every session pair, and the old repos with status manual.
    Old repos with status history are skipped (read-only, moved to govbot-history)."""
    config = yaml.safe_load(text)
    pairs, _ = _jurisdictions_module().load_pairs(config)
    repos = []
    for p in pairs:
        repos.append({
            "name": f"{p['state'].upper()} {p['session']}", "state": p["state"], "session": p["session"],
            "kind": "pair", "scraper": p["scraper_full"], "data": p["data_full"], "schedule": p["schedule"],
            "runner": p["settings"]["runner"], "seeded": bool(p["seed_from"]),
            # Patched and local scrapers (pipeline-manager README, "Patched and local scrapers"): load_pairs checked both.
            "patch": p.get("patch"), "local_reason": p["settings"].get("local_reason"),
        })
    default_runner = config["defaults"]["runner"]
    for st, entry in config["states"].items():
        old = entry.get("old_repos") or {}
        if old.get("status") != "manual":
            continue
        repos.append({
            "name": st.upper(), "state": st, "session": None, "kind": "old",
            "scraper": old["scraper"], "data": old["data"], "schedule": entry.get("scrape_cron") or "manual",
            "runner": entry.get("runner", default_runner), "seeded": False,
            "patch": None, "local_reason": None,
        })
    return sorted(repos, key=lambda r: r["scraper"])


def _iso(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def _utc_seconds(s):
    """An API time as "YYYY-MM-DDTHH:MM:SS" UTC, the form a job log's line stamps start with."""
    return dt.datetime.fromisoformat(s.replace("Z", "+00:00")).astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")


def _jobs(api, repo, run_id):
    jobs = api.get(f"repos/{repo}/actions/runs/{run_id}/jobs?filter=latest&per_page=100")["jobs"]
    started = [j["started_at"] for j in jobs if j.get("started_at")]
    completed = [j["completed_at"] for j in jobs if j.get("completed_at")]
    all_done = jobs and all(j.get("status") == "completed" for j in jobs)
    failed = next((j for j in jobs if j.get("conclusion") == "failure"), None)
    steps = (failed or {}).get("steps") or []
    i = next((k for k, st in enumerate(steps) if st.get("conclusion") == "failure"), None)
    step = steps[i] if i is not None else None
    window = None
    if step and step.get("started_at") and step.get("completed_at"):
        start = _utc_seconds(step["started_at"])
        before = steps[i - 1].get("completed_at") if i > 0 else None
        # Times are whole seconds: when the step before ended in this step's first second, that second's
        # lines may be the step before's, so it's left out (review #464, third 5).
        window = (start, _utc_seconds(step["completed_at"]), bool(before) and _utc_seconds(before) == start)
    return {
        "failed_job_id": failed and failed["id"], "failed_step": step and step.get("name"), "failed_window": window,
        "started_at": min(started) if started else None,
        "completed_at": max(completed) if all_done and completed else None,
        "runner_name": next((j["runner_name"] for j in jobs if j.get("runner_name")), None),
        "waiting_self_hosted": any(j.get("status") in ("queued", "waiting", "pending") and not j.get("runner_name")
                                   and "self-hosted" in (j.get("labels") or []) for j in jobs),
    }


def _summary(api, repo, run_id):
    arts = api.get(f"repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100")["artifacts"]
    art = next((a for a in arts if a["name"].startswith("audit-summary")), None)
    if art is None:
        return None, "no audit-summary artifact"
    if art.get("expired"):
        return None, "audit-summary artifact expired"
    return json.loads(api.artifact_file(repo, art["id"], "audit-summary.json")), None


def _failure(api, repo, rec):
    """What a failed run died of: its failed job's last exception line (one log read per failed run; the
    verdict is final after it). Never a guess: a log that can't be read says why, and `retry` is True when
    reading it again could work (judge.py reads it again for RETRY_HOURS, refreshing only the cause)."""
    out = {"line": None, "step": rec.pop("failed_step", None), "log_error": None, "retry": False}
    job = rec.pop("failed_job_id", None)
    window = rec.pop("failed_window", None)
    if not job:
        if rec.get("jobs_failed"):
            out["log_error"], out["retry"] = "jobs not read", True
        else:  # e.g. its job was cancelled by timeout-minutes: there's no failed job's log to read
            out["no_failed_job"] = True
        return out
    # Only the failed step's lines are ever read: with no failed step (e.g. the runner lost contact
    # mid-job), or no times for it, the log isn't searched (review #464, third 2).
    if not out["step"]:
        out["no_failed_step"] = True
        return out
    if not window:
        out["log_error"] = "the failed step has no start and end times, so its lines can't be told apart"
        return out
    try:
        out["line"] = cause.last_exception(api.job_log(repo, job), window)  # the failed step's lines only
    except ApiError as e:
        out["log_error"] = str(e)
        # Gone (404, 410) or refused (401, 403, not a rate limit): reading again won't change the answer.
        out["retry"] = e.status not in (401, 403, 404, 410) or "rate limit" in str(e).lower()
    except Exception as e:  # noqa: BLE001 - one unreadable log must never stop the audit
        out["log_error"], out["retry"] = f"{type(e).__name__}: {e}", True
    return out


# Format's likely vote-key renames in the data repo (#684, actions/format/utils/bill_guards.py, RENAMES_FILE): one
# JSON line per pair, deduped by (path, old_key, new_key), appended to and never removed; the file exists only once the
# repo has one. The relabel tool lists each pair it relabelled in a manifest in RELABELS_DIR, one file per relabel. A
# pair is pending until a manifest lists it: the same roll call is logged twice until then, and readers read it twice.
RENAMES_FILE = ".windycivi/vote_key_renames.jsonl"
RELABELS_DIR = ".windycivi/relabels"
RELABEL_MANIFEST = re.compile(r"\d{4}-\d{2}-\d{2}-vote-keys-[0-9a-f]{7,40}\.jsonl")
RENAMES_READ = "vote-key renames"  # how a read that failed starts its error line (judge keeps the item as it was)
RELABELS_NOTE = "vote-key relabels"  # a file in RELABELS_DIR that isn't read: named, and the item is judged as usual
MAX_MANIFESTS = 200  # more than this is a ValueError, not hundreds of calls on the token's rate limit
RENAME_RULE = re.compile(r"[a-z_]{1,40}")  # a rule goes into the posted line: never a mention, link or long text
RENAME_VOTES = ("identical", "differs", "ambiguous")
# An old key that came back after the relabel (format, #699, actions/format/utils/bill_guards.py RETURNS_FILE): one
# JSON line per (path, old_key, new_key, night), appended to and never removed. new_key is the key the relabel gave
# (the last one, for a key relabelled twice). A return is settled only by a manifest line for the same (path, old_key,
# new_key) marked "settles_return": true, relabelled or kept, whose night is the return's or later (agreed with format
# fixes, 2027-01-01): the relabel's own lines never settle one.
RETURNS_FILE = ".windycivi/vote_key_returns.jsonl"
RETURNS_READ = "vote-key returns"  # how a read of it that failed starts its error line (judge keeps the item)
RETURN_VOTES = ("identical", "differs", "no_line")  # against the new key's newest line; no_line: it has none
RETURN_NIGHT = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
MAX_EXAMPLES = 5


def _cap(value, n=40):
    """A value from a data repo, as an error line shows it: its repr without backticks, cut to n characters, inside
    backticks, so a mention ("@someone"), a link or other markdown in it is inert in a GitHub comment or Slack. Every
    data-repo value that reaches "Couldn't read" goes through it."""
    text = repr(value).replace("`", "")
    return f"`{text if len(text) <= n else text[:n] + '…'}`"


def _jsonl(text, where, fields):
    """The (path, old_key, new_key) of each line, and the line. Raises ValueError, naming the file and line, on a line
    that isn't a JSON object with those as strings: a broken file is named, never read as fewer pairs. Lines end at
    "\n" only (format writes with ensure_ascii=False, so a key may hold U+2028 or U+0085, which splitlines() splits).
    A generator: each parsed line is dropped once its caller has taken what it needs."""
    for n, line in enumerate(text.split("\n"), 1):
        if not line.strip():
            continue
        try:
            e = json.loads(line)
        except ValueError as err:
            raise ValueError(f"{where} line {n}: not JSON ({_cap(str(err), 80)})") from None
        if not isinstance(e, dict):
            raise ValueError(f"{where} line {n}: not a JSON object")
        bad = [f for f in fields if not isinstance(e.get(f), str) or not e[f]]
        if bad:
            raise ValueError(f"{where} line {n}: no {', '.join(bad)}")
        yield n, (e["path"], e["old_key"], e["new_key"]), e


RELABEL_ACTIONS = ("relabelled", "kept", "declined")
DECLINE_REASON = re.compile(r"[a-z_]{1,40}")  # a reason goes into the posted line, as a rule does


def _manifest_lines(manifests):
    """(the line's (path, old_key, new_key), its action, the line) of every manifest line, manifests by name and lines
    in file order. A line with an action other than RELABEL_ACTIONS, or a kept or declined line without a reason in
    [a-z_]{1,40}, is a ValueError naming the file and line."""
    for name, text in sorted(manifests.items()):
        where = f"{RELABELS_DIR}/{name}"
        for n, ident, e in _jsonl(text, where, ("path", "old_key", "new_key", "action")):
            if e["action"] not in RELABEL_ACTIONS:
                raise ValueError(f"{where} line {n}: unknown action {_cap(e['action'])}")
            if e["action"] != "relabelled":  # a reason on a relabelled line, if any, isn't read
                reason = e.get("reason")
                if not isinstance(reason, str) or not DECLINE_REASON.fullmatch(reason):
                    raise ValueError(f"{where} line {n}: {e['action']} with no readable reason ({_cap(reason)})")
            yield ident, e["action"], e


def _utc_night(value):
    """A night as a UTC datetime (no offset: UTC), or None when it doesn't read (not a string, not ISO, out of range)."""
    if not isinstance(value, str):
        return None
    try:
        t = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
        return (t if t.tzinfo else t.replace(tzinfo=dt.timezone.utc)).astimezone(dt.timezone.utc)
    except (ValueError, OverflowError):
        return None


def pending_renames(renames_text, manifests):
    """{"pending": {night: {rule: n}}, "person": {night: {reason: pairs}}, "groups": {night: n}, "largest_group": n,
    "pairs": n, "done": n, "kept": n, "manifests": n} from vote_key_renames.jsonl's text and the manifests' texts ({file
    name: text}). A pair is its (path, old_key, new_key); `night` is the UTC time format first noted it (the scrape's
    commit time). Each manifest line (#688) has an "action":
    - "relabelled", or "kept" (a person decided it's no rename: the new key stays a roll call of its own): done
      ("done"; "kept" counts those only kept). Either wins over a "declined" line for the same pair, in any manifest
      and in any order;
    - "declined": a person decides.
    A kept or declined line needs a "reason" in [a-z_]{1,40} (#688: kept's default is "person_separate"); a relabelled
    line's isn't read. Any other action, or none, or such a line without a readable reason, is a ValueError; every
    other field (a "note", prose, #688's ids and commits, a person's decided_by / superseded_*) isn't read. A manifest
    triple that isn't in the renames file (a person keeping a separate roll call) is ignored: not counted, no error.
    A pair in no manifest is pending ("pending": a relabel OK is waiting), unless it's "ambiguous" (two or more new
    keys could be the one old vote; one line per candidate). An ambiguous group, (path, old_key, night), is done only
    when every candidate is. Otherwise its open candidates are a person's, counted as pairs under their decline reason
    (the first, sorted, if they differ) or "ambiguous"; "groups" counts the groups under "ambiguous", "largest_group"
    their most candidates. "person" counts pairs, so it adds up with "pending" and "done" to "pairs". A pair declined
    more than once shows the last reason in manifest order: manifests by name, so by the date in it, and two of one
    day by the rest of the name (the commit); lines in file order. Errors give the line number and capped values."""
    pairs = {}
    for n, ident, e in _jsonl(renames_text, RENAMES_FILE, ("path", "old_key", "new_key", "rule", "vote", "night")):
        if not RENAME_RULE.fullmatch(e["rule"]):
            raise ValueError(f"{RENAMES_FILE} line {n}: unknown rule {_cap(e['rule'])}")
        if e["vote"] not in RENAME_VOTES:
            raise ValueError(f"{RENAMES_FILE} line {n}: unknown vote {_cap(e['vote'])}")
        t = _utc_night(e["night"])
        if t is None:
            raise ValueError(f"{RENAMES_FILE} line {n}: unreadable night {_cap(e['night'])}")
        night = _iso(t)
        pairs.setdefault(ident, (night, e["rule"], e["vote"] == "ambiguous"))
    relabelled, kept, declined = set(), set(), {}
    for ident, action, e in _manifest_lines(manifests):
        if action == "relabelled":
            relabelled.add(ident)
        elif action == "kept":
            kept.add(ident)
        else:
            declined[ident] = e["reason"]  # the last in manifest order is the one shown
    done = relabelled | kept
    pending, person = defaultdict(Counter), defaultdict(Counter)
    groups = defaultdict(list)  # (path, old_key, night) -> its candidates
    for ident, (night, rule, ambiguous) in pairs.items():
        if ambiguous:
            groups[(ident[0], ident[1], night)].append(ident)
        elif ident in declined and ident not in done:
            person[night][declined[ident]] += 1
        elif ident not in done:
            pending[night][rule] += 1
    unsure, largest = Counter(), 0
    for (_, _, night), idents in groups.items():
        still = [i for i in idents if i not in done]
        if not still:
            continue
        reason = min((declined[i] for i in still if i in declined), default="ambiguous")
        person[night][reason] += len(still)
        if reason == "ambiguous":
            unsure[night] += 1
            largest = max(largest, len(idents))
    return {"pending": {k: dict(v) for k, v in pending.items()}, "person": {k: dict(v) for k, v in person.items()},
            "groups": dict(unsure), "largest_group": largest, "pairs": len(pairs), "done": len(pairs.keys() & done),
            "kept": len(pairs.keys() & (kept - relabelled)), "manifests": len(manifests)}


def _key_vote(votes):
    """One key's vote from the votes of its open returns: "identical" only when every one is (#702 at 3543453
    relabels a key again only then; an earlier "differs" isn't hidden by a later "identical"), else "differs" when
    any is, else "no_line". #702 calls both of the last "return_differs"."""
    votes = set(votes)
    return "identical" if votes == {"identical"} else "differs" if "differs" in votes else "no_line"


def open_returns(returns_text, manifests):
    """{"open": {vote: keys}, "since": night | None, "examples": [...], "keys": n, "returns": n, "settled": n} from
    vote_key_returns.jsonl's text and the manifests' texts ({file name: text}). A return is a line's (path, old_key,
    new_key, night): the old key came back after the relabel, at that night (UTC, YYYY-MM-DDTHH:MM:SSZ). It's settled
    only by a manifest line for the same (path, old_key, new_key), as written (a key relabelled twice, K→N→M, has its
    return written as K→M, and its settling line too), marked "settles_return": true (JSON true; a string or 1 isn't),
    relabelled or kept, whose night is the return's or later. The relabel's own lines carry no settles_return and
    never settle one: a return's night is a scrape's commit time, which needn't come after the relabel's. A manifest
    line without a night that reads settles nothing (the return stays open, never cleared by mistake). A return the
    writer noted after it was already settled (an old scrape formatted again) carries "after_settle": the settling
    manifest's name (RELABEL_MANIFEST; anything else is a ValueError naming the line). It's settled only by such a line
    that also carries "settles_after" equal to it, exactly (no ordering of names); a return without after_settle only
    by one without settles_after, and a settles_after that isn't a string settles nothing (agreed with format fixes,
    2027-01-01, "settles_after: exact match"). A return is (path, old_key, new_key, night, after_settle), a missing
    after_settle a value of its own.
    Open returns count per key, (path, old_key, new_key), however many nights it came back on: "open" counts the keys
    by the votes of all their open returns, i.e. every return since its last settle (_key_vote: "identical" only when
    every one was, as #702 settles a key only then; otherwise "differs" if any differed, else "no_line": the new key
    had no line to compare);
    "since" is the oldest open night; "examples" the first MAX_EXAMPLES keys by their oldest open night, then path and
    keys, each with its latest open night and its open nights. "returns" and "settled" count lines. A line without
    path, old_key, new_key, night or vote as strings, a vote outside RETURN_VOTES or a night in another form is a
    ValueError naming the line (the item is kept as it was); the same return written twice counts once."""
    returns = {}
    for n, (path, old, new), e in _jsonl(returns_text, RETURNS_FILE, ("path", "old_key", "new_key", "night", "vote")):
        if e["vote"] not in RETURN_VOTES:
            raise ValueError(f"{RETURNS_FILE} line {n}: unknown vote {_cap(e['vote'])}")
        night = _utc_night(e["night"]) if RETURN_NIGHT.fullmatch(e["night"]) else None
        if night is None:
            raise ValueError(f"{RETURNS_FILE} line {n}: unreadable night {_cap(e['night'])}")
        after = e.get("after_settle")
        if "after_settle" in e and not (isinstance(after, str) and RELABEL_MANIFEST.fullmatch(after)):
            raise ValueError(f"{RETURNS_FILE} line {n}: after_settle isn't a manifest's name ({_cap(after)})")
        bill = e.get("bill") if isinstance(e.get("bill"), str) else path.rsplit("/", 1)[-1]
        returns.setdefault((path, old, new, night, after), (e["vote"], bill))
    settled_at = {}  # ((path, old_key, new_key), its settles_after or None) -> the latest night of a settling line
    for ident, action, e in _manifest_lines(manifests):
        if e.get("settles_return") is not True or action not in ("relabelled", "kept"):
            continue
        after = e.get("settles_after")
        if "settles_after" in e and not isinstance(after, str):
            continue  # settles nothing
        night = _utc_night(e.get("night"))
        if night is not None and ((ident, after) not in settled_at or night > settled_at[(ident, after)]):
            settled_at[(ident, after)] = night
    keys = defaultdict(list)  # (path, old_key, new_key) -> its open returns, (night, after_settle, vote, bill)
    for (path, old, new, night, after), (vote, bill) in returns.items():
        at = settled_at.get(((path, old, new), after))
        if at is None or at < night:
            keys[(path, old, new)].append((night, after, vote, bill))
    still = []  # (its oldest open night, the key, its latest open return), oldest first
    for ident, nights in keys.items():
        nights.sort(key=lambda x: (x[0], x[1] or ""))
        still.append((nights[0][0], ident, nights[-1]))
    still.sort(key=lambda x: (x[0], x[1]))
    votes = {ident: _key_vote(v for _, _, v, _ in nights) for ident, nights in keys.items()}
    return {"open": dict(Counter(votes[ident] for _, ident, _ in still)),
            "since": _iso(still[0][0]) if still else None,
            "examples": [{"bill": latest[3], "old_key": old, "new_key": new, "vote": votes[(path, old, new)],
                          "night": _iso(latest[0]), "nights": len(keys[(path, old, new)]),
                          **({"after_settle": latest[1]} if latest[1] is not None else {})}
                         for _, (path, old, new), latest in still[:MAX_EXAMPLES]],
            "keys": len(still), "returns": len(returns),
            "settled": len(returns) - sum(len(v) for v in keys.values())}


# Votes format set aside as not their bill's (#714, actions/format/utils/set_aside.py): dated before their session's
# start and before the bill's first action, or the bill has none (IA's 746 votes from the 2026 journals, filed under
# 2027-2028). One JSON line per vote log line, appended to and never rewritten: "bill", "route" (ROUTES there), "from"
# (folded only), "reason", "vote_date", "session_start", "first_action", "night" (the scrape commit's time, with its
# offset; the auditor doesn't use it) and "line" (the log line, byte for byte). At <data repo root>/.windycivi/errors/
# (confirmed with format fixes, 2027-01-02). A repo without the file has set nothing aside: normal, nothing to say.
SET_ASIDE_FILE = ".windycivi/errors/placeholder_votes_set_aside.jsonl"
SET_ASIDE_READ = "set-aside votes"  # how a read of it that failed starts its error line (judge keeps the item)
SET_ASIDE_ROUTES = ("took_placeholder", "folded", "filed")
# first_action is null for both no-action reasons; no_action_dates: the bill has actions, none with a usable date
SET_ASIDE_REASONS = ("before_session_and_first_action", "before_session_no_actions", "before_session_no_action_dates")
MAX_SET_ASIDE_BYTES = 100 * 2**20  # the contents API's own limit; IA's 746 lines are 8.2 MB (a line holds the vote)
MAX_SET_ASIDE_PROBLEMS = 100  # lines that don't read, named one by one (all are counted)


def set_aside_counts(text):
    """{"lines", "runs", "problems", "problem_count"} of the set-aside file's text. A line counts when it's a JSON
    object with "bill" and "line" as strings and a route and reason format writes (SET_ASIDE_ROUTES, _REASONS); any
    other line is a problem: [its line number in the file (blank lines count for the number, not as lines), what,
    its position among the lines (from 0), a hash of the line], the first MAX_SET_ASIDE_PROBLEMS of them (all are
    counted). Lines end at "\n" only, as in _jsonl (a vote may hold U+2028). "runs" counts consecutive lines of one
    (route, reason) in file order, so the judge can tell the lines added since its last read (the file only grows);
    the hash tells a known bad line from a new one in a file that shrank."""
    runs, problems, count, lines = [], [], 0, 0
    for n, raw in enumerate(text.split("\n"), 1):
        if not raw.strip():
            continue
        lines += 1
        try:
            e = json.loads(raw)
        except (ValueError, RecursionError) as err:
            e, what = None, f"not JSON ({_cap(str(err), 80)})"
        else:
            what = None
        if what is None and not isinstance(e, dict):
            what = "not a JSON object"
        elif what is None:
            missing = [f for f in ("bill", "line") if not isinstance(e.get(f), str) or not e[f]]
            if missing:
                what = f"no {', '.join(missing)}"
            elif e.get("route") not in SET_ASIDE_ROUTES:
                what = f"unknown route {_cap(e.get('route'))}"
            elif e.get("reason") not in SET_ASIDE_REASONS:
                what = f"unknown reason {_cap(e.get('reason'))}"
        key = [None, None] if what else [e["route"], e["reason"]]
        if what:
            count += 1
            if len(problems) < MAX_SET_ASIDE_PROBLEMS:
                problems.append([n, what, lines - 1, hashlib.sha1(raw.encode("utf-8")).hexdigest()[:16]])
        if runs and runs[-1][:2] == key:
            runs[-1][2] += 1
        else:
            runs.append(key + [1])
    return {"lines": lines, "runs": runs, "problems": problems, "problem_count": count}


def _blob_sha(body):
    """Git's blob sha of the bytes: what the contents API names the file's version by."""
    return hashlib.sha1(b"blob %d\0" % len(body) + body).hexdigest()


def read_set_aside(api, data, seen_sha=None):
    """The data repo's set-aside file (set_aside_counts, with its blob sha and size), None when it has none (a 404),
    or {"sha", "bytes", "unchanged": true} when its sha is `seen_sha`, the one the last audit read: 1 call, nothing
    downloaded. The file only grows, and only on a night format sets a vote aside, so most nights it's that one call.
    Changed, it's read whole (over MAX_SET_ASIDE_BYTES: a ValueError, not read): the contents answer itself up to
    1 MB, else 1 more call. The sha kept is the one of the bytes read, so a file that changed between the two calls
    is read again the next night."""
    meta = _maybe(api.get, f"repos/{data}/contents/{SET_ASIDE_FILE}")
    if meta is None:
        return None
    if not isinstance(meta, dict) or meta.get("type") != "file" or not isinstance(meta.get("sha"), str):
        raise ValueError(f"{SET_ASIDE_FILE} isn't a file")
    size = meta.get("size")
    if meta["sha"] == seen_sha:
        return {"sha": seen_sha, "bytes": size, "unchanged": True}
    if isinstance(size, int) and size > MAX_SET_ASIDE_BYTES:
        raise ValueError(f"{SET_ASIDE_FILE} is {size:,} bytes (over {MAX_SET_ASIDE_BYTES:,}): not read")
    if meta.get("encoding") == "base64":
        body = base64.b64decode(meta.get("content") or "")
    else:  # over 1 MB the contents answer holds no content
        body = api.raw_bytes(data, SET_ASIDE_FILE, None, MAX_SET_ASIDE_BYTES)
    # errors="replace": a line cut mid-letter is a line that isn't JSON, never the whole file unreadable (review #717);
    # the sha is the original bytes'
    return {"sha": _blob_sha(body), "bytes": len(body), **set_aside_counts(body.decode("utf-8", errors="replace"))}


MAX_FILE_BYTES = 20 * 2**20  # one renames file or manifest; nj-222's renames file is 938 KB, nj-221's ~2 MB
MAX_REPO_BYTES = 50 * 2**20  # the renames file and every manifest of one repo


def _size(what, text, total, together="the renames file and manifests"):
    """total + text's size in bytes; a ValueError over MAX_FILE_BYTES, or with total over MAX_REPO_BYTES."""
    n = len(text.encode("utf-8"))
    if n > MAX_FILE_BYTES:
        raise ValueError(f"{what} is {n:,} bytes (over {MAX_FILE_BYTES:,}): not read")
    if total + n > MAX_REPO_BYTES:
        raise ValueError(f"{together} are over {MAX_REPO_BYTES:,} bytes: not read")
    return total + n


def _read_manifests(api, data, total, together="the renames file and manifests"):
    """({name: text} of the manifests in RELABELS_DIR, the .jsonl files there not named as a manifest, the total
    bytes): 1 call for the listing (no folder is no manifests) and 1 per manifest, at most MAX_MANIFESTS. Sizes are
    checked from the listing before any manifest is read, and each read again."""
    listing = _maybe(api.get, f"repos/{data}/contents/{RELABELS_DIR}")
    if listing is not None and not isinstance(listing, list):
        raise ValueError(f"{RELABELS_DIR} is not a folder")
    files = {str(e.get("name")): e.get("size") for e in listing or [] if isinstance(e, dict) and e.get("type") == "file"}
    names = sorted(n for n in files if RELABEL_MANIFEST.fullmatch(n))
    if len(names) > MAX_MANIFESTS:
        raise ValueError(f"{len(names)} manifests in {RELABELS_DIR} (over {MAX_MANIFESTS}): not read")
    listed = total
    for n in names:  # before any download, from the listing's sizes
        if isinstance(files[n], int) and files[n] > MAX_FILE_BYTES:
            raise ValueError(f"{RELABELS_DIR}/{n} is {files[n]:,} bytes (over {MAX_FILE_BYTES:,}): not read")
        listed += files[n] if isinstance(files[n], int) else 0
    if listed > MAX_REPO_BYTES:
        raise ValueError(f"{together} are over {MAX_REPO_BYTES:,} bytes: not read")
    manifests = {}
    for n in names:
        manifests[n] = api.raw(data, f"{RELABELS_DIR}/{n}", None, MAX_FILE_BYTES)
        total = _size(f"{RELABELS_DIR}/{n}", manifests[n], total, together)
    return manifests, sorted(n for n in files if n.endswith(".jsonl") and not RELABEL_MANIFEST.fullmatch(n)), total


def _read_returns(api, data, seen):
    """(the data repo's open returns (open_returns) or None when it has no RETURNS_FILE, the misnamed .jsonl files in
    RELABELS_DIR when this read listed them, else []): 1 call; the manifests the renames read read (seen) are used
    as they are, and a listing or download of them that failed there fails here too, never tried again. Only when
    the renames read didn't get to the manifests (a repo without a renames file) 1 for the listing and 1 per manifest.
    Same limits as the renames read, the returns file counted in the repo's total."""
    try:
        text = _maybe(api.raw, data, RETURNS_FILE, None, MAX_FILE_BYTES)
        if text is None:
            return None, []
        together = "the returns file, renames file and manifests"
        total = _size(RETURNS_FILE, text, seen.get("total", 0), together)
        if "failed" in seen:
            raise ValueError(f"the manifests didn't read ({seen['failed']})")
        ignored = []
        if "manifests" in seen:
            manifests = seen["manifests"]
        else:
            manifests, ignored, _ = _read_manifests(api, data, total, together)
        return open_returns(text, manifests), ignored
    except (OverflowError, RecursionError) as e:
        raise ValueError(f"{type(e).__name__} reading it") from None


def _read_renames(api, data, seen=None):
    """(the data repo's pending likely renames or None when it has no renames file, the .jsonl files in RELABELS_DIR
    not named as a manifest). 1 call for a repo without the file (most); with it, 1 more for the relabels listing and
    1 per manifest (at most MAX_MANIFESTS). A file over MAX_FILE_BYTES, or over MAX_REPO_BYTES together, is a
    ValueError: the manifests' sizes are checked from the listing before any is read, and each read is checked too
    (github_api.raw stops reading past the limit). OverflowError and RecursionError (a night out of range, JSON nested
    too deep) become a ValueError, so a broken file is named and never stops the audit. What was read whole goes into
    seen ("manifests", "total"; "failed": why the manifests didn't read), so the returns read never reads them
    again."""
    try:
        text = _maybe(api.raw, data, RENAMES_FILE, None, MAX_FILE_BYTES)
        if text is None:
            return None, []
        total = _size(RENAMES_FILE, text, 0)
        seen = {} if seen is None else seen
        seen["total"] = total
        try:
            manifests, ignored, seen["total"] = _read_manifests(api, data, total)
        except (ApiError, ValueError, OverflowError, RecursionError) as e:
            seen["failed"] = e  # the returns read fails the same way, without listing or downloading them again
            raise
        seen["manifests"] = manifests  # before they're parsed: a bad line in one fails both reads, each on its own
        return pending_renames(text, manifests), ignored
    except (OverflowError, RecursionError) as e:
        raise ValueError(f"{type(e).__name__} reading it") from None


def _maybe(fn, *args):
    """The file's text, or None when it doesn't exist (404)."""
    try:
        return fn(*args)
    except ApiError as e:
        if e.status == 404:
            return None
        raise


def _data_bills_before(api, data, state, session, before, summary_before=None):
    """Bill folders for this session in the data repo at its last commit before `before` (the count_ours.py
    definition). 0 when the repo has no commit yet, or no folder for the session while the scraper's own count
    before the run (`summary_before`) is 0 too: a fresh pair. Raises ValueError when the listing is truncated, or
    when the folder isn't where it should be though the scraper counted bills before (a path or session-name
    mismatch would read as "0 → N"): a partial or wrong count is never used."""
    try:
        commits = api.get(f"repos/{data}/commits?until={before}&per_page=1")
    except ApiError as e:
        if e.status == 409:  # an empty repository
            return 0
        raise
    if not commits:
        # A recreated repo (the fresh-repos plan: one commit, dated the move day) has no commit before a run made
        # before the move: "0 before" would read as the whole repo new. Only a fresh pair starts from 0.
        if summary_before:
            raise ValueError(f"no commit before the run, though the scraper counted {summary_before:,} bills before "
                             f"(the data repo was created or replaced after it?)")
        return 0
    sha = commits[0]["sha"]
    base = f"country:us/state:{state}/sessions"

    def absent(where):  # review (12-10), 3: a missing folder is 0 only for a pair with nothing before
        if summary_before:
            raise ValueError(f"no {where} at {sha[:8]}, though the scraper counted {summary_before:,} bills before")
        return 0
    entries = _maybe(api.get, f"repos/{data}/contents/{base}?ref={sha}")
    folder = [e for e in entries or [] if e["type"] == "dir" and e["name"].lower() == (session or "").lower()]
    if not folder:
        return absent(f"{base}/{session}")
    bills = [e for e in api.get(f"repos/{data}/git/trees/{folder[0]['sha']}")["tree"]
             if e["type"] == "tree" and e["path"] == "bills"]
    if not bills:
        return absent(f"{base}/{folder[0]['name']}/bills")
    tree = api.get(f"repos/{data}/git/trees/{bills[0]['sha']}")
    if tree.get("truncated"):
        raise ValueError("the bills listing is truncated")
    return sum(1 for e in tree["tree"] if e["type"] == "tree")


def fetch_repo(api, repo, now, since, known_ids, set_aside_sha=None):
    """One scraper repo (and its data repo). Every read that fails is named in repo['errors']. `set_aside_sha`: the
    set-aside file's sha the last audit read (judge.set_aside_seen), not downloaded again while it's the same."""
    r = dict(repo, not_created=False, cron_live=None, workflow_state=None, runs=[], warning_history=None,
             new_bills_seen=None, format_runs=None, vote_key_renames=None, vote_key_returns=None, set_aside=None,
             errors=[])
    scr, data = repo["scraper"], repo["data"]

    def attempt(what, fn):
        try:
            return fn()
        except (ApiError, ValueError, KeyError, json.JSONDecodeError) as e:
            r["errors"].append(f"{what}: {e}")
            return None

    # A pair listed in jurisdictions.yml before its scraper repo is made: one fact, not four 404s. The repo itself
    # is read only after the workflow's 404 (1 more call), so a 404 inside a repo that exists stays an error. A repo
    # with runs judged before that now reads 404 (deleted, made private) isn't "not created": its 404s stay errors.
    try:
        wf = api.get(f"repos/{scr}/actions/workflows/{WORKFLOW}")
    except (ApiError, ValueError, KeyError, json.JSONDecodeError) as e:  # a garbled reply is an error, as attempt()
        wf = None
        if (isinstance(e, ApiError) and e.status == 404 and not known_ids
                and attempt("scraper repo", lambda: _maybe(api.get, f"repos/{scr}") is None)):
            r["not_created"] = True
            return r
        r["errors"].append(f"workflow: {e}")
    r["workflow_state"] = wf and wf.get("state")
    text = attempt("workflow file", lambda: api.raw(scr, f".github/workflows/{WORKFLOW}"))
    if text is not None:
        r["cron_live"] = [m.group(1).strip() for m in CRON_LINE.finditer(text)]
    runs = attempt("run history", lambda: api.get_pages(
        f"repos/{scr}/actions/workflows/{WORKFLOW}/runs?created=>={since[:10]}", "workflow_runs")) or []
    for run in sorted(runs, key=lambda x: x["created_at"]):
        rec = {
            "id": run["id"], "event": run["event"], "status": run["status"], "conclusion": run["conclusion"],
            "created_at": run["created_at"], "html_url": run["html_url"],
            "started_at": run.get("run_started_at"), "completed_at": None, "runner_name": None,
            "waiting_self_hosted": False, "summary": None, "summary_error": None,
            "known": run["id"] in known_ids,
        }
        if not rec["known"]:
            jobs = attempt(f"jobs of run {run['id']}", lambda: _jobs(api, scr, run["id"]))
            if jobs:
                rec.update(jobs)
            else:
                rec["jobs_failed"] = True
            if run["conclusion"] == "failure":
                rec["failure"] = _failure(api, scr, rec)
            rec.pop("failed_job_id", None)  # kept in "failure" only
            rec.pop("failed_step", None)
            rec.pop("failed_window", None)
            if run["status"] == "completed":
                got = attempt(f"summary of run {run['id']}", lambda: _summary(api, scr, run["id"]))
                if got:
                    rec["summary"], rec["summary_error"] = got
                    if run["event"] != "schedule" and repo["kind"] == "pair" and rec["summary"]:
                        # 12-10: NY's manual run said +10,908 (14,647 → 25,555); the data repo held 25,503 (+52)
                        def count(rec=rec, run=run):
                            try:
                                return _data_bills_before(api, data, repo["state"], repo["session"], run["created_at"],
                                                          rec["summary"].get("distinct_bills_before"))
                            except ApiError:  # the call failed: read again later. (A ValueError, a count that
                                rec["fetch_failed"] = True  # was refused on purpose, would fail the same way again.)
                                raise
                        rec["data_bills_before"] = attempt(f"data repo bill count before run {run['id']}", count)
                else:  # the read failed (detail in errors): the judge retries it for a while
                    rec["summary_error"], rec["fetch_failed"] = "summary could not be fetched", True
        r["runs"].append(rec)
    # A 404 here is an absence, not a read error: a new pair has no warning history until its first
    # scrape records one, and no latest_timestamp_seen.txt until format first writes one.
    wh = attempt("warning_history.json", lambda: _maybe(api.raw, scr, ".windycivi/warning_history.json"))
    r["warning_history"] = json.loads(wh) if wh else None
    lts = attempt("latest_timestamp_seen.txt", lambda: _maybe(api.raw, data, ".windycivi/latest_timestamp_seen.txt"))
    r["new_bills_file"] = lts is not None
    if lts:
        r["new_bills_seen"] = json.loads(lts).get("new_bills_seen") or {}
    # No renames file (a 404) or no relabels folder is none; a line that isn't what format or the relabel writes, or
    # a read that failed, is named in errors, and the repo's item is kept as it was.
    seen = {}  # the manifests, once the renames read has read them whole
    def misnamed(ignored):  # the first 5 named, the rest counted
        if ignored:
            more = f" and {len(ignored) - 5:,} more" if len(ignored) > 5 else ""
            r["errors"].append(f"{RELABELS_NOTE}: {', '.join(f'{RELABELS_DIR}/{_cap(n, 80)}' for n in ignored[:5])}"
                               f"{more} not read (a manifest is named <YYYY-MM-DD>-vote-keys-<commit7>.jsonl), so "
                               f"{'they relabel' if len(ignored) > 1 else 'it relabels'} nothing")
    got = attempt(RENAMES_READ, lambda: _read_renames(api, data, seen))
    if got is not None:
        r["vote_key_renames"], ignored = got
        misnamed(ignored)
    # No returns file (a 404) is none; a line that isn't what format writes, or a read that failed, is named in errors
    # and the repo's returns item is kept as it was. Misnamed manifests are named by whichever read listed them.
    got = attempt(RETURNS_READ, lambda: _read_returns(api, data, seen))
    if got is not None:
        r["vote_key_returns"], ignored = got
        misnamed(ignored)
    # No set-aside file (a 404) is normal; a read that failed is named in errors and the repo's item is kept as it was.
    r["set_aside"] = attempt(SET_ASIDE_READ, lambda: read_set_aside(api, data, set_aside_sha))
    fsince = _iso(now - dt.timedelta(days=3))[:10]
    fruns = attempt("format runs", lambda: api.get_pages(
        f"repos/{data}/actions/workflows/format.yml/runs?created=>={fsince}", "workflow_runs", max_pages=1))
    if fruns is not None:
        r["format_runs"] = sorted(({"created_at": f["created_at"], "status": f["status"],
                                    "conclusion": f["conclusion"]} for f in fruns), key=lambda f: f["created_at"])
    return r


UPSTREAM = "openstates/openstates-scrapers"
# Builds and tags openstates/scrapers:latest on every push to main (and on tags): the newest successful run's commit
# is what `latest` holds (its .github/workflows/docker.yml, read 2026-12-30).
UPSTREAM_IMAGE_WORKFLOW = "docker.yml"
# Each patched file costs up to 2 calls; more than this means a stale base_upstream (e.g. left behind by a rebase).
MAX_PATCH_FILES = 20


def _in(api, repo, older, newer):
    """True when commit `older` is in `newer`'s history (compare: newer is ahead of, or the same as, older)."""
    status = api.get(f"repos/{repo}/compare/{older}...{newer}?per_page=1")["status"]
    return status in ("ahead", "identical")


def fetch_patch(api, repo):
    """What the auditor needs about a session running our fix (judge: the "Patched scrapers" section and its items).
    Read-only, public repos. Each read that fails is named in `errors` under its fact, and that fact is None: never
    a quiet result. Only for the stages that publish from our image."""
    p = repo["patch"]
    f = {"pr": None, "latest": None, "files": None, "upstream": None, "provenance": None, "errors": {}}

    def attempt(what, fn):
        try:
            return fn()
        except (ApiError, ValueError, KeyError, TypeError, json.JSONDecodeError) as e:
            f["errors"][what] = str(e)
            return None

    if p.get("our_pr"):
        pr_repo, number = p["our_pr"].split("#")
        pr = attempt("pr", lambda: api.get(f"repos/{pr_repo}/pulls/{number}"))
        if pr is not None:
            f["pr"] = {"state": pr["state"], "merged": bool(pr.get("merged")), "merged_at": pr.get("merged_at"),
                       "closed_at": pr.get("closed_at"), "merge_commit_sha": pr.get("merge_commit_sha"),
                       "html_url": pr.get("html_url")}
            if f["pr"]["merged"] and f["pr"]["merge_commit_sha"]:
                def latest():
                    runs = api.get(f"repos/{UPSTREAM}/actions/workflows/{UPSTREAM_IMAGE_WORKFLOW}/runs"
                                   f"?status=success&per_page=1")["workflow_runs"]
                    if not runs:
                        return {"built_sha": None, "built_at": None, "contains_fix": False}
                    head = runs[0]["head_sha"]
                    return {"built_sha": head, "built_at": runs[0]["created_at"], "html_url": runs[0].get("html_url"),
                            "contains_fix": _in(api, UPSTREAM, f["pr"]["merge_commit_sha"], head)}
                f["latest"] = attempt("latest", latest)
    fork = p["fork_branch"].split(":")[0]
    cmp = attempt("files", lambda: api.get(f"repos/{fork}/compare/{p['base_upstream']}...{p['fix_commit']}"))
    if cmp is not None:
        f["files"] = sorted(x["filename"] for x in cmp.get("files") or [])
        if len(f["files"]) > MAX_PATCH_FILES:
            f["errors"]["files"] = (f"{len(f['files'])} files differ between base_upstream and fix_commit (over "
                                    f"{MAX_PATCH_FILES}): not checked; is base_upstream current?")
            f["files"] = None
    # Upstream changing a file under our fix means a rebase, until our own PR is merged (the merge changes it too).
    # With our PR's state unread, whether it's merged is unknown: not checked, never a guess (a false "rebase").
    if p.get("our_pr") and "pr" in f["errors"]:
        f["errors"]["upstream"] = "not checked: our PR's state wasn't read"
    elif f["files"] is not None and not (f["pr"] or {}).get("merged"):
        def changes():
            out = {}
            for name in f["files"]:
                newest = api.get(f"repos/{UPSTREAM}/commits?sha=main&path={urllib.parse.quote(name)}&per_page=1")
                if not newest:  # a file our fix adds: nothing upstream to rebase on
                    out[name] = {"changed": False}
                    continue
                c = newest[0]
                changed = not _in(api, UPSTREAM, c["sha"], p["base_upstream"])
                out[name] = {"changed": changed, "sha": c["sha"], "date": c["commit"]["committer"]["date"],
                             "html_url": c.get("html_url")}
            return out
        f["upstream"] = attempt("upstream", changes)
    prov = attempt("provenance", lambda: _maybe(api.get, f"repos/{repo['data']}/contents/PROVENANCE.md"))
    if "provenance" not in f["errors"]:
        f["provenance"] = prov is not None
    return f


def find_renames(api, previous, listed):
    """Scraper repos the auditor checked before that GitHub renamed to one it checks now (12-12: the 9
    `<st>-legislation` scrapers become `<st>-<session>-scraper`). The old name answers with the repo under its new
    name, so the rename is read from GitHub itself, never from a list kept by hand.
    Returns ({old: new}, {old: error}); a 404 is a repo that's gone, not a rename."""
    by_lower = {k.lower(): k for k in listed}
    renamed, errors = {}, {}
    for old in sorted(set(previous) - set(listed)):
        try:
            got = api.get(f"repos/{old}")
        except ApiError as e:
            if e.status != 404:
                errors[old] = str(e)
            continue
        new = by_lower.get((got.get("full_name") or "").lower())
        if new and new != old:
            renamed[old] = new
    return renamed, errors


def fetch_facts(api, now, since, known_ids_by_repo, jurisdictions_text=None, only=None, previous=(),
                set_aside_seen=None):
    """All facts for one audit. `known_ids_by_repo`: run ids already judged (from state.json). `previous`: the
    scraper repos the last audits checked (judge.previous_repos), to find the ones renamed since. `set_aside_seen`:
    {data repo: the set-aside file's sha the last audit read} (judge.set_aside_seen)."""
    facts = {"now": _iso(now), "jurisdictions_error": None, "repos": [], "renamed": {}, "rename_errors": {}}
    try:
        if jurisdictions_text is None:
            jurisdictions_text = api.raw("chihacknight/govbot", "actions/pipeline-manager/jurisdictions.yml", ref="main")
        repos = repos_from_jurisdictions(jurisdictions_text)
    except (ApiError, yaml.YAMLError, SystemExit, KeyError) as e:
        facts["jurisdictions_error"] = str(e)
        return facts
    facts["renamed"], facts["rename_errors"] = find_renames(api, previous, [r["scraper"] for r in repos])
    known = dict(known_ids_by_repo)
    for old, new in facts["renamed"].items():  # its runs were judged under the old name: not read again
        known[new] = list(known.get(new, [])) + list(known.get(old, []))
    for repo in repos:
        if only and repo["scraper"] not in only:
            continue
        r = fetch_repo(api, repo, now, since, set(known.get(repo["scraper"], [])),
                       (set_aside_seen or {}).get(repo["data"]))
        if (repo.get("patch") or {}).get("stage") in patch_fetched():
            r["patch_facts"] = fetch_patch(api, repo)
        facts["repos"].append(r)
    return facts
