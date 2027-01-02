"""Per-state audit settings (decision 8 of the auditor build plan).

`audit-settings.yml` lives in the private auditor repo, next to the auditor's state. It is resolved
in this order, the most specific winning:

    code defaults -> the file's `defaults` -> groups (in the order listed) -> the state -> the session

A repo's runner group (`runner-github`, `runner-proxy`, `runner-self-hosted`) is applied first among
the groups, taken from `jurisdictions.yml`'s `runner:`, so a state that changes runner changes its
audit settings with no edit to this file.

Nothing fails quietly: an unknown or misspelled setting, a value of the wrong type, an unknown group,
or a group/state/session that sets a value without a `why`, is returned as a problem for the daily
log's health line (and the setting falls back to the less specific value).
"""

# Every setting the auditor understands: name -> (default, one sentence). A new customization is
# added here first. Values used only by later stages are read and checked now, so a typo shows up
# the day it's written, not the day stage B or C starts using it.
KNOWN_SETTINGS = {
    "not_updated_needs_you": (3, "Scheduled runs in a row that didn't update the data before it needs you."),
    "failed_runs_needs_you": (3, "Scheduled runs in a row that failed before it needs you."),
    "fleet_min_states": (3, "Distinct states whose scheduled runs failed on the same day with the same cause (cause.py) that "
                         "make one fleet item instead of one each."),
    "stuck_run_hours": (24, "A run queued or running this long counts as a failed run."),
    "missed_run_log_hours": (30, "Hours since the last scheduled run was created before the daily log says so."),
    "missed_run_needs_you_hours": (54, "Hours since the last scheduled run was created before it needs you."),
    "max_schedule_delay_hours": (24, "How late GitHub may create a scheduled run before that day counts as dropped."),
    "run_interval_hours": (0, "Hours between a pair's scheduled runs, for the missed-run limits. 0: read from its cron (CA "
                              "2025-26's monthly `3 7 2 * *` waits for its next slot); set it only for a cron that can't be "
                              "read."),
    "skipped_bill_heads_up": (3, "Scheduled runs in a row the same bill is skipped before a heads-up."),
    "same_item_within_runs": (2, "A problem that comes back within this many runs after clearing is the same item."),
    "known_ongoing_days": (30, "Items open longer than this move to 'known ongoing' in the weekly summary."),
    "missed_run_note": ("", "Words added to a missed or stuck run, e.g. 'Ida offline?'."),
    "report_proxy_use": (False, "List this repo's runs and hours through the proxy (time, not cost)."),
    # Patched scrapers (jurisdictions.yml `patch:`): when a stage is ready to move.
    "patch_back_days": (7, "Days at stage back (the default image again) before it needs you: one compared run, then "
                           "delete the entry."),
    # Stage C (quiet in session) and stage B (the session list): read and checked now.
    "quiet_days": (14, "Stage C: days in session without new bills before it's flagged."),
    "second_count": (None, "Stage B: an independent bill count, {source, url}."),
}

# The 2027 test period (build plan, "Before 2027: freeze and check"; as the 2026 held-out test froze
# history-analysis/frozen-settings.json): every value the judge decides "late" with, frozen in frozen-settings.json
# and hashed here. The auditor says in its health line when the live audit-settings.yml isn't this set. Changing
# any of them means a new test period: regenerate the file (python3 settings.py freeze audit-settings.example.yml)
# and this hash, and say so in the PR.
FROZEN_FILE = "frozen-settings.json"
FROZEN_SHA256 = "b98711df8e7f2ed98cf305c5ff1f23569d7fac94096e377a0fa9d14427b1729d"


def _without_why(value):
    if isinstance(value, dict):
        return {k: _without_why(v) for k, v in value.items() if k != "why"}
    if isinstance(value, list):
        return [_without_why(v) for v in value]
    return value


def frozen_set(doc, judge_constants):
    """Everything the judge decides "late" with: every setting's code default, the settings file as read (so its
    comments, key order and `why` wording don't count; its values, groups and states do), and the judge's own
    time limits."""
    return {"defaults": {k: v[0] for k, v in sorted(KNOWN_SETTINGS.items())},
            "settings_file": _without_why(doc) if isinstance(doc, dict) else None,
            "judge": dict(sorted(judge_constants.items()))}


def frozen_sha(doc, judge_constants):
    """The sha256 of frozen_set's canonical JSON (sorted keys, no spaces, UTF-8)."""
    import hashlib
    import json
    # default=str: an unquoted YAML date (`since: 2027-01-05`) is a date object; check() names it, the hash mustn't crash
    text = json.dumps(frozen_set(doc, judge_constants), sort_keys=True, separators=(",", ":"), ensure_ascii=False,
                      default=str)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


RUNNER_GROUP = {"github": "runner-github", "proxy": "runner-proxy", "self-hosted": "runner-self-hosted"}
META_KEYS = {"why", "groups", "sessions"}


def _type_ok(name, value):
    default = KNOWN_SETTINGS[name][0]
    if default is None:
        return isinstance(value, dict)
    if isinstance(default, bool):
        return isinstance(value, bool)
    if isinstance(default, int):
        return isinstance(value, int) and not isinstance(value, bool) and value >= 0
    return isinstance(value, type(default))


def _layer(where, block, problems, needs_why=True):
    """The valid settings of one block; problems appended for everything else."""
    out = {}
    if block is None:
        return out
    if not isinstance(block, dict):
        problems.append(f"{where}: not a mapping")
        return out
    for key, value in block.items():
        if key in META_KEYS:
            continue
        if key not in KNOWN_SETTINGS:
            problems.append(f"{where}: unknown setting `{key}`")
        elif not _type_ok(key, value):
            problems.append(f"{where}: `{key}` has the wrong type ({value!r})")
        else:
            out[key] = value
    if out and needs_why and not str(block.get("why") or "").strip():
        problems.append(f"{where}: sets {', '.join(sorted(out))} without a `why`")
        return {}
    return out


def check(doc):
    """Problems with the file as a whole (an empty list = fine). Per-repo problems come from resolve()."""
    problems = []
    if doc is None:
        return problems
    if not isinstance(doc, dict):
        return ["audit-settings.yml: not a mapping"]
    for key in doc:
        if key not in ("defaults", "groups", "states"):
            problems.append(f"audit-settings.yml: unknown top-level key `{key}`")
    _layer("defaults", doc.get("defaults"), problems, needs_why=False)
    for name, block in sorted((doc.get("groups") or {}).items()):
        _layer(f"group {name}", block, problems)
    for st, block in sorted((doc.get("states") or {}).items()):
        _layer(f"state {st}", block, problems)
        for g in (block or {}).get("groups") or []:
            if g not in (doc.get("groups") or {}):
                problems.append(f"state {st}: unknown group `{g}`")
        for sid, sblock in sorted(((block or {}).get("sessions") or {}).items()):
            _layer(f"state {st} session {sid}", sblock, problems)
    return problems


def resolve(doc, state, session, runner):
    """Settings for one repo: (values, sources). sources[name] says where a non-default value came
    from ("group slow-territory", "state vi", ...), so the line it changes can say so."""
    doc = doc if isinstance(doc, dict) else {}
    values = {k: v[0] for k, v in KNOWN_SETTINGS.items()}
    sources = {}
    scratch = []  # problems are reported once by check(); resolve() only applies what's valid

    def apply(layer, source):
        for k, v in layer.items():
            values[k] = v
            sources[k] = source

    for k, v in _layer("defaults", doc.get("defaults"), scratch, needs_why=False).items():
        values[k] = v
    groups_doc = doc.get("groups") or {}
    state_block = (doc.get("states") or {}).get(state) or {}
    groups = [RUNNER_GROUP.get(runner, f"runner-{runner}")] + list(state_block.get("groups") or [])
    for g in groups:
        if g in groups_doc:
            apply(_layer(f"group {g}", groups_doc[g], scratch), f"group {g}")
    apply(_layer(f"state {state}", state_block, scratch), f"state {state}")
    if session is not None:
        sblock = (state_block.get("sessions") or {}).get(str(session)) or {}
        apply(_layer(f"state {state} session {session}", sblock, scratch), f"{state} {session}")
    return values, sources


if __name__ == "__main__":  # python3 settings.py freeze audit-settings.example.yml: write FROZEN_FILE, print its hash
    import json
    import sys
    from pathlib import Path

    import yaml

    import judge
    if sys.argv[1:2] != ["freeze"] or len(sys.argv) != 3:
        raise SystemExit("usage: settings.py freeze SETTINGS.yml")
    doc = yaml.safe_load(Path(sys.argv[2]).read_text())
    if check(doc):
        raise SystemExit(f"not frozen, the file has problems: {check(doc)}")
    here = Path(__file__).resolve().parent
    (here / FROZEN_FILE).write_text(json.dumps(frozen_set(doc, judge.LATE_CONSTANTS), indent=1, sort_keys=True,
                                               ensure_ascii=False) + "\n")
    print(frozen_sha(doc, judge.LATE_CONSTANTS))
