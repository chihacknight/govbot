"""The report as markdown: the daily log, the "needs you" comment (only when something is new or back) and the
weekly summary (Sundays). Written for a teammate who hasn't followed along: plain words, since when,
the evidence, what to check first. Facts only: never the scrape summary's guesses ("likely out of
session"), never line counts (insertions/deletions count changed lines, not bills).
"""
import settings as settings_mod
from fetch import patch_fetched
from judge import LIMIT_LINE, checked_notes


def _list(names):
    return ", ".join(names) if names else "none"


NOT_CHECKED = "not checked (jurisdictions.yml unreadable)"


def _set_aside_text(s):
    """One data repo's set-aside votes: tonight's new lines, then all, each per route/reason."""
    def per(counts):
        return ", ".join(f"{n:,} {x}" for x, n in counts.items())
    n_new, n_all = sum(s["new"].values()), sum(s["total"].values())
    text = f"{s['name']}: " + (f"{n_new:,} new ({per(s['new'])}), " if n_new else "none new, ")
    text += f"{n_all:,} in all" + (f" ({per(s['total'])})" if s["total"] and s["total"] != s["new"] else "")
    if s.get("new_problems"):
        text += f", {s['new_problems']:,} new that don't read (Needs you)"
    if s.get("known_problems"):
        since = f" (known since {s['known_since']})" if s.get("known_since") else " (known)"
        text += f", {s['known_problems']:,} line{'' if s['known_problems'] == 1 else 's'} that don't read{since}"
    return text + (f"; {s['note']}" if s.get("note") else "")


def daily_log(rep):
    """Every section whose input failed says "not checked", never a quiet result."""
    jur = rep["jurisdictions_error"]
    day = rep.get("day") or rep["now"][:10]
    when = f"{rep['now'][11:16]} UTC" if day == rep["now"][:10] else f"audit run {rep['now'][5:10]} {rep['now'][11:16]} UTC"
    out = [f"### Daily log, {day} ({when})", ""]
    health = f"**Auditor:** ran {rep['now'][11:16]} UTC, {rep['repos_checked']} scraper repos checked"
    health += "; first run, so only the last 24 h are listed." if rep["first_run"] else "."
    if rep["jurisdictions_error"]:
        health += f" **Couldn't read jurisdictions.yml** ({rep['jurisdictions_error']}): nothing else checked."
    out.append(health)
    if rep.get("started_note"):
        out.append(rep["started_note"])
    if rep["unreadable"]:
        out.append("**Couldn't read:** " + "; ".join(rep["unreadable"]))
    if jur:
        out.append(f"**Needs you:** {NOT_CHECKED}; {len(rep['open_items'])} open from before, kept open.")
    elif rep["new_items"] or rep.get("back_items"):
        parts = [f"{len(rep['new_items'])} new"] if rep["new_items"] else []
        parts += [f"{len(rep['back_items'])} back"] if rep.get("back_items") else []
        out.append(f"**Needs you:** {', '.join(parts)}, {len(rep['open_items'])} open (see the Needs you issue).")
    elif rep["open_items"]:
        out.append(f"**Needs you:** nothing new; {len(rep['open_items'])} open.")
    # Tamara, 12-10: an item that cleared is named here on the day it clears, never in Needs you. "Cleared", not
    # "fixed itself": the auditor can't tell a self-fix from someone's fix.
    for it in rep.get("cleared_today") or []:
        out.append(f"**Cleared:** {it['what']} (open since {it['opened_at'][:10]}); no longer in Needs you.")
    out.append("")

    if rep.get("list_first") is not None:
        out.append(f"**jurisdictions.yml:** the auditor's list ({rep['list_first']} repos) is saved for the first "
                   f"time; changes to it are reported from the next run.")
    if rep.get("renamed"):
        out.append("**Renamed on GitHub (the same scraper repo):** "
                   + ", ".join(f"{old} → {new}" for old, new in rep["renamed"])
                   + ". Its runs, open problems and reported new bills carry over.")
    if rep["list_added"] or rep["list_removed"]:
        changes = []
        if rep["list_added"]:
            changes.append(f"added: {_list(rep['list_added'])}")
        if rep["list_removed"]:
            changes.append(f"no longer listed, not checked: {_list(rep['list_removed'])}")
        out.append("**The auditor's list from jurisdictions.yml, since the last run:** " + "; ".join(changes) + ".")
        for it in rep["closed_items"]:
            out.append(f"- Closed, not fixed: {it['what']} (since {it.get('since_prefix', '')}{it['since'][:10]}): "
                       f"{it['closed_why']}.")
    if rep.get("not_created"):
        out.append(f"**Listed, not created yet:** {_list(rep['not_created'])} (in jurisdictions.yml, no scraper repo on "
                   f"GitHub yet: nothing to check, not a failure).")
    for line in rep["fleet"]:
        out.append(f"**Fleet:** {line}")
    for line in rep.get("possibly_shared") or []:
        out.append(f"**Same error, different sites:** {line}")
    for line in rep.get("separate_failures") or []:
        out.append(f"**Failed, separate causes:** {line}")
    problems = [r for r in rep["runs"] if r["kind"] != "updated"]
    updated = [r for r in rep["runs"] if r["kind"] == "updated"]
    if problems:
        out.append("**Not updated, failed or still running:**")
        for r in problems:
            n, at_least = r["streak"]
            streak = f" ({at_least}{n} scheduled runs in a row without an update)" if n >= 2 else ""
            out.append(f"- **{r['name']}**{streak}: " + "; ".join(r["lines"]))
    if updated:
        # One line for all of them (decision 5: no line per green run); detail only where it matters.
        short, detail = [], []
        for r in updated:
            short.append(_short(r))
            notes = _notes(r)
            if notes:
                detail.append(f"- {r['name']}: {notes}")
        out.append(f"**Updated ({len(updated)}):** " + ", ".join(short))
        out += detail
    if jur:
        out.append(f"**Runs:** {NOT_CHECKED}.")
    elif rep["runs_not_checked"]:
        out.append(f"**Runs not checked** (run history unreadable; their open items kept): {_list(rep['runs_not_checked'])}")
        if not rep["runs"]:
            out.append("**Runs:** none finished since the last log in the other repos.")
    elif not rep["runs"]:
        out.append("**Runs:** none finished since the last log.")
    if any(r["manual"] for r in rep["runs"]):
        out.append("_Manual runs are listed but never counted in streaks: a same-day rerun replays that day's cached pages._")
    for line in rep["run_problems"]:
        out.append(f"- {line}")
    for line in rep["schedule_off"]:
        out.append(f"- {line}")

    nb = rep["new_bills"]
    bills = []
    if nb:
        bills.append(", ".join(f"{n} +{d:,}" + (" (first run: every bill counts as new)" if first else "")
                               + (f" ({day})" if day != rep["now"][:10] else "")
                               for n, day, d, first in nb))
    if rep["format_ran"]:
        bills.append(f"no new bills (format ran): {_list(rep['format_ran'])}")
    if rep["format_running"]:
        bills.append(f"format still running: {_list(rep['format_running'])}")
    if rep["format_failed"]:
        bills.append(f"format failed: {_list(rep['format_failed'])}")
    if rep["format_not_run"]:
        bills.append(f"format didn't run: {_list(rep['format_not_run'])}")
    if rep["bills_no_record"]:
        bills.append(f"no new-bill record yet (format hasn't written one): {_list(rep['bills_no_record'])}")
    if rep["bills_unreadable"]:
        bills.append(f"couldn't read: {_list(rep['bills_unreadable'])}")
    if rep["bills_not_checked"]:
        bills.append(f"not checked (run history unreadable): {_list(rep['bills_not_checked'])}")
    if jur:
        bills = [NOT_CHECKED]
    out.append("**New bills (recorded by format):** " + ("; ".join(bills) if bills else "nothing to report"))
    if rep.get("set_aside") and not jur:
        out.append("**Votes set aside by format** (not their bill's: dated before the session's start and the bill's "
                   "first action, or it has none): " + "; ".join(_set_aside_text(s) for s in rep["set_aside"]) + ".")

    unread = (f" Not checked (run or job history unreadable): {_list(rep['proxy_not_checked'])}."
              if rep["proxy_not_checked"] else "")
    if jur:
        out.append(f"**Proxy:** {NOT_CHECKED}.")
    elif rep["proxy"]:
        total_runs = sum(n for _, n, _ in rep["proxy"])
        total_h = sum(h for _, _, h in rep["proxy"])
        per = ", ".join(f"{name} {_dur(h)}" + (f" ({n} runs)" if n > 1 else "") for name, n, h in rep["proxy"])
        out.append(f"**Proxy:** {total_runs} runs, {_dur(total_h)} ({per}). Time, not cost.{unread}")
    elif unread:
        out.append(f"**Proxy:** no runs through the proxy in the repos read.{unread}")
    else:
        out.append("**Proxy:** no runs through the proxy since the last log.")
    if rep["heads_up"]:
        out.append("**Heads-up:** " + "; ".join(rep["heads_up"]))

    # Each check says what it found, or that it didn't run; never "OK" for an input that failed.
    health = ["all inputs read" if not rep["unreadable"] and not jur else "some inputs unreadable (above)"]
    if rep["settings_problems"]:
        health.append("audit-settings.yml: " + "; ".join(rep["settings_problems"]))
    if rep.get("settings_not_frozen"):
        health.append(f"settings aren't the frozen 2027 set (sha256 {rep['settings_not_frozen'][:12]}, frozen "
                      f"{settings_mod.FROZEN_SHA256[:12]}): a new test period")
    if not rep["settings_problems"] and not rep.get("settings_not_frozen"):
        health.append("settings OK")
    if jur:
        health.append(f"live crons {NOT_CHECKED}")
    else:
        if rep["cron_mismatches"]:
            health.append("live cron differs from jurisdictions.yml: " + "; ".join(rep["cron_mismatches"]))
        if rep["cron_not_checked"]:
            health.append(f"live cron not checked (workflow file unreadable): {_list(rep['cron_not_checked'])}")
        if not rep["cron_mismatches"]:
            health.append(("every other live cron matches" if rep["cron_not_checked"] else "every live cron matches")
                          + " jurisdictions.yml")
    if rep["fallback_reads"]:
        health.append(f"{rep['fallback_reads']} runs read from warning_history.json (no summary artifact)")
    out += ["", "**Health:** " + "; ".join(health) + ".",
            "", f"_{LIMIT_LINE}_"]
    return "\n".join(out) + "\n"


def _dur(h):
    return f"{h * 60:.0f} min" if h < 1 else f"{h:.1f} h"


def _short(r):
    """'MT 2027 +258', 'OH no new bills', 'IL 104th (manual) no new bills'."""
    parts = []
    for v in r["updated"]:
        b0, b1 = v["bills_before"], v["bills_after"]
        tag = "" if v["scheduled"] else " (manual)"
        if b0 is None or b1 is None:
            parts.append(f"{r['name']}{tag}")
        elif b1 > b0:
            parts.append(f"{r['name']}{tag} +{b1 - b0:,}")
        elif b1 < b0:
            parts.append(f"{r['name']}{tag} down {b0 - b1:,}")
        else:
            parts.append(f"{r['name']}{tag} no new bills")
    return ", ".join(parts)


def _notes(r):
    """The exceptions worth a line of their own: skipped bills, bills down, counts not recorded."""
    notes = []
    for v in r["updated"]:
        b0, b1 = v["bills_before"], v["bills_after"]
        if b0 is not None and b1 is not None and b1 < b0:
            notes.append(f"bills went down: {b0:,} → {b1:,}")
        if v["skipped"]:
            t = f"updated, {len(v['skipped'])} bills skipped (page errors): {', '.join(v['skipped'])}"
            if v["skips_truncated"]:
                t += " and possibly more (only the first 5 error lines are kept)"
            notes.append(t)
        if v["counts_recorded"] is False:
            notes.append("counts not recorded")
        if b0 is None or b1 is None:
            notes.append("bill count not recorded" if v["via"] == "summary" else "updated (from warning_history; no bill numbers)")
    return "; ".join(dict.fromkeys(notes))


def _item(it, back=False):
    if back:  # Tamara, 12-10: a problem back after clearing needs fixing again
        when = f"back since {it.get('back_since_prefix', '')}{it['back_since'][:10]}; first opened {it['opened_at'][:10]}"
    else:
        when = f"since {it.get('since_prefix', '')}{it['since'][:10]}"
    lines = [f"- {'Back: ' if back else ''}**{it['what']}** ({when})"]
    if it.get("evidence"):
        lines.append(f"  Evidence: {it['evidence']}")
    lines.append(f"  Check first: {it['check']}.")
    if it.get("setting"):
        lines.append(f"  Custom setting: {it['setting']}.")
    return "\n".join(lines)


def needs_you(rep):
    """None unless something appeared that needs fixing now: a new item, or one back after clearing (Tamara, 12-10:
    Needs you is only what needs fixing now; what fixed itself is in the logs)."""
    back = rep.get("back_items") or []
    if not rep["new_items"] and not back:
        return None
    out = [f"### Needs you, {rep.get('day') or rep['now'][:10]}", ""]
    out += [_item(it) for it in rep["new_items"]]
    out += [_item(it, back=True) for it in back]
    others = len(rep["open_items"]) - len(rep["new_items"]) - len(back)
    if others:
        out += ["", f"Still open from before: {others} (the weekly summary lists them)."]
    return "\n".join(out) + "\n"


def weekly(rep):
    w = rep["weekly"]
    if w is None:
        return None
    out = [f"### Weekly summary, {rep.get('day') or rep['now'][:10]}", "",
           "Posted every Sunday, even when nothing is wrong: a missing one means the auditor isn't running.", ""]
    if rep["jurisdictions_error"]:
        out += [f"Today's checks didn't run (jurisdictions.yml unreadable): the open items below are as they were "
                f"after the last audit, not checked today.", ""]
    if w["open"]:
        out.append("**Open:**")
        out += [f"- {it['what']}: day {d}" for it, d in w["open"]]
    else:
        out.append("**Open:** nothing.")
    if w["ongoing"]:
        out.append("**Known ongoing** (open over 30 days):")
        out += [f"- {it['what']}: day {d}" for it, d in w["ongoing"]]
    if w["cleared"]:
        out.append("**Cleared this week:** " + "; ".join(c["what"] for c in w["cleared"]))
    if w.get("closed"):
        out.append("**No longer checked this week** (not in the auditor's list from jurisdictions.yml; closed, "
                   "not fixed): "
                   + "; ".join(c["what"] for c in w["closed"]))
    out += _patched_section(rep)
    out += ["", f"_{LIMIT_LINE}_"]
    return "\n".join(out) + "\n"


def _patched_line(row):
    """One patched session in the weekly section: stage, days, and what the auditor read (⚠️ where it needs a look)."""
    p, f = row["patch"], row["facts"]
    bits = [f"{row['stage']}, day {row['days']} (since {row['since']})"]
    if row["stage"] == "running-patched":  # judged by hand, recorded in the entry (actions/pipeline-manager/README.md, "Checked")
        c = row["checked"]
        bits.append(f"checked {p['checked']} on {p['fix_commit'][:9]} ({checked_notes(p)})" if c == "yes" else
                    f"⚠️ checked {p['checked']} on {p['checked_commit'][:9]}, but the fix is now {p['fix_commit'][:9]}: "
                    "check it again, or move `checked_commit` if the fix's code is the same" if c == "stale" else
                    "not checked yet (recorded by hand: `checked`, `checked_commit`, `checked_notes`)")
    if row["stage"] == "back":
        bits.append("on OpenStates' image again: one compared run, then delete the entry")
    if row["stage"] in patch_fetched():
        if not f:
            bits.append("⚠️ not checked (no facts read)")
            return f"- {row['name']}: " + "; ".join(bits) + "."
        err = f.get("errors") or {}
        pr, latest = f.get("pr"), f.get("latest")
        if p.get("our_pr"):
            if "pr" in err:
                bits.append(f"⚠️ {p['our_pr']} not checked")
            elif pr["merged"]:
                where = ("⚠️ in openstates/scrapers:latest not checked" if "latest" in err else
                         "in openstates/scrapers:latest" if (latest or {}).get("contains_fix") else
                         "not yet in openstates/scrapers:latest")
                bits.append(f"{p['our_pr']} merged {(pr['merged_at'] or '')[:10]}, {where}")
            elif pr["state"] == "closed":
                bits.append(f"⚠️ {p['our_pr']} closed without merging")
            else:
                bits.append(f"{p['our_pr']} open")
        elif p.get("our_issue"):
            bits.append(f"{p['our_issue']} opened, no PR yet")
        if "files" in err or "upstream" in err:
            bits.append("⚠️ upstream changes not checked")
        elif f.get("upstream") is not None:
            changed = [n for n, c in f["upstream"].items() if c.get("changed")]
            bits.append(f"⚠️ changed upstream: {', '.join(f'`{n}`' for n in changed)}" if changed else
                        f"{', '.join(f'`{n}`' for n in f['files']) or 'no files'} unchanged upstream since "
                        f"{p['base_upstream'][:9]}")
        if "provenance" in err:
            bits.append("⚠️ PROVENANCE.md not checked")
        else:
            bits.append("PROVENANCE.md present" if f.get("provenance") else "⚠️ no PROVENANCE.md")
    return f"- {row['name']}: " + "; ".join(bits) + "."


def _patched_section(rep):
    """The weekly "Patched scrapers" section (briefs/patched-scrapers.md); none when jurisdictions.yml has neither kind."""
    patched, local = rep.get("patched") or [], rep.get("local") or []
    if not patched and not local:
        return []
    out = ["", "**Patched scrapers** (our fix of an OpenStates scraper, until OpenStates releases it):"]
    out += [_patched_line(row) for row in patched] or ["- none"]
    if local:
        out.append("**Staying local** (on the home runner for good): "
                   + "; ".join(f"{x['name']} ({x['reason']})" for x in local) + ".")
    return out
