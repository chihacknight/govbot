"""Which sessions a data repo holds, a state's settings, and which lines a run can carry over: shared by build,
check, commit and lean, so the builder works for any repo, not only the session someone wrote settings for.

- A repo's sessions are its `country:us/state:<st>/sessions/<session>/bills` folders. Most repos hold one; the
  older `<st>-legislation` repos hold several, and each run builds one of them (--session).
- A state's settings (states.json) apply to every session of the state. `checked_on` names the session someone
  checked them against; lines for any other session say so in their not_checked. A state with no settings gets
  empty ones (every rule is optional), and every line says that no one has checked the state's sources.
"""
import json, os, re

HERE = os.path.dirname(os.path.abspath(__file__))


# Keys in a state's entry that are extract's, not the builder's: a rebuild token alone is no settings.
EXTRACT_KEYS = ("rebuild",)
# Keys that say what the state publishes, like source_map.csv, not how its fields are sorted: alone they are no
# settings either (the state's fields are still read by their names), and they apply with settings or without.
MAP_KEYS = ("none_for_bill_types",)


def settings_from(states, st):
    """The state's settings in a states.json's contents, without extract's keys or the map's; {} when that leaves none.
    Raises ValueError on an each_link it can't use (check_each_link)."""
    cfg = {k: v for k, v in (states.get(st) or {}).items() if k not in EXTRACT_KEYS + MAP_KEYS}
    check_each_link(cfg, st)
    return cfg


def check_each_link(cfg, st):
    """each_link: true on a document rule (document_sources) makes one line per link of a matching document, for a
    state whose documents list several different files under one note (WA's "Report": the analysis before the
    hearing and each committee's report). Only there, only true or false, and not on a rule that skips. Raises
    ValueError, naming states.json and the state, on any other use."""
    for i, r in enumerate(cfg.get("document_sources") or []):
        if isinstance(r, dict) and "each_link" in r:
            if not isinstance(r["each_link"], bool):
                raise ValueError(f"states.json {st}: document_sources rule {i + 1}: each_link is true or false, "
                                 f"not {r['each_link']!r}")
            if r.get("skip"):
                raise ValueError(f"states.json {st}: document_sources rule {i + 1}: each_link on a rule that skips "
                                 f"its documents")

    def elsewhere(x, path):
        if isinstance(x, dict):
            for k, v in x.items():
                if k == "each_link" and not (len(path) == 2 and path[0] == "document_sources"):
                    return "/".join(map(str, path + [k]))
                found = elsewhere(v, path + [k])
                if found:
                    return found
        elif isinstance(x, list):
            for i, v in enumerate(x):
                found = elsewhere(v, path + [i])
                if found:
                    return found
        return None
    where = elsewhere(cfg, [])
    if where:
        raise ValueError(f"states.json {st}: each_link belongs on a document_sources rule only, not at {where}")


def none_for_bill_types_from(states, st):
    """The state's none_for_bill_types rules, checked: [{source, classification: [..], note}]. A bill whose
    OpenStates classification includes one of a rule's gets none_for_this_bill for that source when it has no
    evidence line for it: the state publishes none for that type of bill (IA's simple and concurrent resolutions
    have no EXPLANATION). Raises ValueError on a rule that isn't of that shape."""
    rules = (states.get(st) or {}).get("none_for_bill_types", [])
    if not isinstance(rules, list):
        raise ValueError(f"states.json {st}: none_for_bill_types is a list of rules, not {rules!r}")
    for r in rules:
        ok = (isinstance(r, dict) and set(r) == {"source", "classification", "note"} and isinstance(r["source"], str)
              and isinstance(r["classification"], list) and r["classification"]
              and all(isinstance(c, str) and c for c in r["classification"])
              and isinstance(r["note"], str) and r["note"].strip())
        if not ok:
            raise ValueError(f"states.json {st}: a none_for_bill_types rule is {{\"source\", \"classification\": "
                             f"[one or more], \"note\"}}, not {r!r}")
    text = sorted({r["source"] for r in rules} & {"state_text", "pdf_text"})
    if text:  # the builder decides those from the versions (not_needed, a PDF beside a text): no rule overrides that
        raise ValueError(f"states.json {st}: none_for_bill_types can't name {', '.join(text)}: a bill's texts are "
                         f"read from its versions")
    seen = [r["source"] for r in rules]
    if len(seen) != len(set(seen)):
        raise ValueError(f"states.json {st}: none_for_bill_types has two rules for one source; join their classifications")
    return rules


def none_for_bill_types(st):
    """The state's none_for_bill_types rules from states.json ([] when it has none)."""
    return none_for_bill_types_from(json.load(open(f"{HERE}/states.json")), st)


def settings(st):
    """The state's settings from states.json, or {} when it has none (an entry with only a rebuild token is none)."""
    return settings_from(json.load(open(f"{HERE}/states.json")), st)


# A state with no settings: OpenStates' standard fields, read as their names say (state_settings_unchecked on
# every line says no one checked that they mean that). Abstracts are labelled by their own note.
DEFAULT_FIELDS = {"title": {"source": "state_title", "label": "title"},
                  "subject": {"source": "state_tags", "label": "subjects"},
                  "abstracts": {"source": "state_summary", "label": "abstract", "label_from_note": True}}
# ... and the fields that aren't read without settings, with the sources their entries could be. A bill with
# one filled never gets "none for this bill" or "not collected" for those sources: its status says unsure.
UNSORTED_FIELDS = {"citations": ["state_statutes"],
                   "documents": ["state_summary", "sponsor_statement", "fiscal_note", "committee_report",
                                 "amendment_summary"]}


def fields(cfg):
    """Which metadata.json fields are read as which source: the settings', or the defaults with no settings."""
    return cfg.get("fields", {}) if cfg else DEFAULT_FIELDS


def sessions_base(st):
    return f"country:us/state:{st}/sessions"


def bills_base(st, sess):
    return f"{sessions_base(st)}/{sess}/bills"


def any_bills_re(st):
    """A regex for the bills folder of any of the state's sessions (no trailing slash)."""
    return rf"{re.escape(sessions_base(st))}/[^/]+/bills"


def sessions_in(repo, st):
    """The sessions the repo's folder holds bills for, sorted."""
    base = f"{repo}/{sessions_base(st)}"
    if not os.path.isdir(base):
        return []
    return sorted(s for s in os.listdir(base) if os.path.isdir(f"{base}/{s}/bills"))


def pick(repo, st, given=None):
    """The session to build: the one given, which the repo must hold, else the repo's only one.
    Raises ValueError, saying what the repo holds, when that can't be told."""
    found = sessions_in(repo, st)
    if given:
        if given not in found:
            raise ValueError(f"the repo has no {bills_base(st, given)} (it holds: {', '.join(found) or 'none'})")
        return given
    if len(found) == 1:
        return found[0]
    if not found:
        raise ValueError(f"the repo has no {sessions_base(st)}/<session>/bills folder")
    raise ValueError(f"the repo holds {len(found)} sessions ({', '.join(found)}): give --session")


def run_not_checked(cfg, sess):
    """What the settings mean for every line of this session: [] when they were checked on it."""
    if not cfg:
        return [{"code": "state_settings_unchecked",
                 "says": "No one has checked this state's bills to say which of its fields and documents count as "
                         "which source (govbot has no settings for it). Its title, subjects and abstracts are copied from "
                         "OpenStates' fields of those names (abstracts as summaries, labelled by their note) and its "
                         "texts are read as they come; its documents and citations aren't sorted into sources, and "
                         "what the state publishes comes only from govbot's source map."}]
    checked = cfg.get("checked_on")
    if checked != sess:
        return [{"code": "settings_checked_on_other_session",
                 "says": f"The settings that sorted this state's fields and documents into sources were checked on "
                         f"its {checked} session, not on this one ({sess}). A field or document named differently "
                         f"here can be missing or in the wrong source."}]
    return []


# The codes of the archive-document fetch's lines (build.py --documents). download_failed and placeholder_only
# are on version lines too; a document's line (no version) has them only from the fetch.
FETCH_CODES = {"fetched_later", "link_gone", "link_refused", "http_error", "too_big", "not_fetched_site_skipped",
               "download_failed", "placeholder_only"}


def fetched_url(line):
    """The link of a line the archive-document fetch made (a document's line, no version, with a fetch-only
    code), else None. A document held has its link in original.source_url."""
    codes = {c["code"] for c in line["caveats"]} | {c["code"] for c in line["not_checked"]}
    if line["version"] is not None or not codes & FETCH_CODES:
        return None
    return line["link"] or (line["original"] or {}).get("source_url")


def carried_kind(line):
    """A line a run without the fetch's record or the raw scrape keeps from the bill's current file
    (build.py --carry-over): 'documents', 'earlier_scrape', or None."""
    if line["how"] == "earlier_scrape":
        return "earlier_scrape"
    return "documents" if fetched_url(line) else None
