# 📊 Windy Civi Data Structures

Complete specification of all data formats produced by the Windy Civi legislative data pipeline.

> **📋 Version 2.0 (Planned)** - This document reflects the **new simplified structure** that will be implemented soon:
>
> - Removed `data_output/` wrapper folder
> - Removed `data_processed/` folder (start at `country:us/`)
> - Renamed `data_not_processed/` → `errors/`
> - Unified federal/state paths (both use `state:{code}`)
>
> See "Migration Guide" at the bottom for upgrade instructions.

---

## 🗂️ Directory Structure

**Note:** Each state/federal jurisdiction has its own repository. The structure below is what exists in each repo.

```
{state}-data-pipeline/                       # e.g., usa-data-pipeline, il-data-pipeline
├── .github/
│   └── workflows/                           # GitHub Actions
├── country:us/
│   └── state:{state_code}/                  # state:usa (federal), state:il, state:tx, etc.
│       └── sessions/{session_id}/
│           ├── bills/{bill_id}/
│           │   ├── metadata.json            # Bill metadata
│           │   ├── action_logs.jsonl        # Every action, one per line, append-only
│           │   ├── vote_event_logs.jsonl    # Every roll call, one per line, append-only (exceptions: relabels/, a placeholder taken over)
│           │   └── files/                   # Bill text
│           └── events/                      # Committee hearings
│               └── {timestamp}_{event}_{hash}.json
├── .windycivi/                              # Pipeline metadata (committed & reused)
│   ├── errors/                              # Processing errors & quality monitoring
│   │   ├── missing_session/                 # Bills without session info
│   │   ├── text_extraction_errors/          # Text extraction failures
│   │   ├── event_archive/                   # Events waiting for their bill, or naming none
│   │   ├── event_failed/                    # Tonight's events that found their bill but weren't saved
│   │   ├── orphaned_placeholders_tracking.json
│   │   └── placeholder_votes_set_aside.jsonl  # Votes dated before their session and bill: not the bill's (only if any)
│   ├── vote_key_renames.jsonl               # Likely vote-key renames, kept until relabelled (only if any)
│   ├── relabels/                            # One manifest per one-time vote-key relabel (only if any)
│   ├── vote_key_returns.jsonl               # Relabelled old keys that came back, kept until settled (only if any)
│   ├── bill_session_mapping.json            # Bill-to-session mappings
│   ├── sessions.json                        # Session metadata
│   └── latest_timestamp_seen.txt            # Last processed timestamp
├── Pipfile                                  # Python dependencies
├── Pipfile.lock
└── README.md
```

### Key Changes from Previous Version:

1. **No `data_output/` wrapper** - Each repo is a data pipeline, so the root IS the output
2. **No `data_processed/` folder** - Start directly with `country:us/`
3. **Uniform jurisdiction naming** - Federal uses `state:usa` (not `congress`)
4. **Everything in `.windycivi/`** - All pipeline metadata grouped in one hidden folder
5. **Flattened metadata files** - Each repo is state-specific, so `sessions.json` instead of `sessions/{state}.json`

### Why This Structure?

- **One repo per jurisdiction** - usa-data-pipeline, il-data-pipeline, tx-data-pipeline, etc.
- **Only 3 root folders** - `.github/`, `country:us/`, `.windycivi/` - clean and minimal
- **Consistent paths** - Same structure for federal and state (simplifies bot code)
- **OpenStates compatible** - Follows OpenCivicData jurisdiction model
- **Hidden pipeline folder** - `.windycivi/` follows Unix convention for configuration/metadata
- **Clear separation** - Legislative data vs. pipeline metadata

### Important: `.windycivi/` is Committed!

The `.windycivi/` folder contains **persistent metadata** that must be:

- ✅ Committed to git after each run
- ✅ Pulled before each run (ensures incremental processing works)
- ✅ Never in `.gitignore`

**Why?** These files enable incremental processing:

- `latest_timestamp_seen.txt` - Prevents reprocessing old data
- `sessions.json` - Maps session IDs to names/dates
- `bill_session_mapping.json` - Links bills without session metadata

Without these files, the pipeline would reprocess everything from scratch each night!

### Example: Federal vs State

**Federal (usa-data-pipeline):**

```
country:us/state:usa/sessions/119/bills/HR1234/metadata.json
```

**State (il-data-pipeline):**

```
country:us/state:il/sessions/103/bills/HB1234/metadata.json
```

**Bot code can now use one pattern:**

```python
def get_bill_path(repo_root, state, session, bill_id):
    return f"{repo_root}/country:us/state:{state}/sessions/{session}/bills/{bill_id}"

# Works for both:
get_bill_path(usa_repo, "usa", "119", "HR1234")  # Federal
get_bill_path(il_repo, "il", "103", "HB1234")    # State
```

---

## 📄 Bill Metadata (`metadata.json`)

The primary data structure for all bills. Includes all bill information plus processing metadata for incremental updates.

### Schema

```json
{
  "legislative_session": "string (required)",
  "identifier": "string (required)",
  "title": "string (required)",
  "from_organization": "string",
  "classification": ["array of strings"],
  "subject": ["array of strings"],
  "abstracts": [
    {
      "abstract": "string",
      "note": "string"
    }
  ],
  "other_titles": [
    {
      "title": "string",
      "note": "string"
    }
  ],
  "other_identifiers": [
    {
      "identifier": "string",
      "scheme": "string"
    }
  ],
  "actions": [
    {
      "description": "string (required)",
      "date": "ISO 8601 datetime (required)",
      "organization_id": "string",
      "classification": ["array of strings"],
      "related_entities": [
        {
          "name": "string",
          "entity_type": "string"
        }
      ],
      "_processing": {
        "log_file_created": "ISO 8601 datetime"
      }
    }
  ],
  "sponsorships": [
    {
      "name": "string (required)",
      "classification": "string",
      "entity_type": "string",
      "primary": "boolean",
      "person_id": "string",
      "organization_id": "string or null"
    }
  ],
  "related_bills": [
    {
      "legislative_session": "string",
      "identifier": "string",
      "relation_type": "string"
    }
  ],
  "versions": [
    {
      "note": "string",
      "date": "ISO 8601 datetime",
      "links": [
        {
          "url": "string (required)",
          "media_type": "string"
        }
      ]
    }
  ],
  "documents": [
    {
      "note": "string",
      "date": "ISO 8601 datetime",
      "links": [
        {
          "url": "string (required)",
          "media_type": "string"
        }
      ]
    }
  ],
  "sources": [
    {
      "url": "string (required)",
      "note": "string"
    }
  ],
  "_processing": {
    "logs_latest_update": "ISO 8601 datetime",
    "content_latest_update": "ISO 8601 datetime (optional)",
    "text_extraction_latest_update": "ISO 8601 datetime (optional)"
  }
}
```

**`other_titles` order:** for usa and ca the list is sorted by (title, note) before `metadata.json` is written,
since their scrapers list the same titles in a new order every night (`SORTED_OTHER_TITLES` in
`handlers/bill.py`); every other jurisdiction keeps the scraped order. The substance ids `other_titles:<i>` follow
that order from the bill's next substance rebuild on: until then, `other_titles:0` in `substance.jsonl` can be a
different title from the first one in `metadata.json`.

### Example

```json
{
  "legislative_session": "119",
  "identifier": "S 1379",
  "title": "REPAIR Act",
  "from_organization": "~{\"classification\": \"upper\"}",
  "classification": ["bill"],
  "subject": ["Transportation", "Consumer Protection"],
  "abstracts": [
    {
      "abstract": "A bill to ensure consumers have access to data relating to their motor vehicles...",
      "note": ""
    }
  ],
  "other_titles": [
    {
      "title": "Right to Equitable and Professional Auto Industry Repair Act",
      "note": "Short title"
    }
  ],
  "actions": [
    {
      "description": "Introduced in Senate",
      "date": "2025-04-09T04:00:00+00:00",
      "organization_id": "~{\"classification\": \"upper\"}",
      "classification": ["introduction"],
      "related_entities": [],
      "_processing": {
        "log_file_created": "2025-10-21T03:26:28Z"
      }
    }
  ],
  "sponsorships": [
    {
      "name": "Josh Hawley",
      "classification": "primary",
      "entity_type": "person",
      "primary": true,
      "person_id": "~{\"name\": \"Josh Hawley\"}",
      "organization_id": null
    }
  ],
  "versions": [
    {
      "note": "Introduced in Senate",
      "date": "2025-04-09",
      "links": [
        {
          "url": "https://www.govinfo.gov/content/pkg/BILLS-119s1379is/xml/BILLS-119s1379is.xml",
          "media_type": "application/xml"
        }
      ]
    }
  ],
  "sources": [
    {
      "url": "https://api.congress.gov/v3/bill/119/s/1379",
      "note": "Congress.gov API"
    }
  ],
  "_processing": {
    "logs_latest_update": "2025-10-21T03:26:28Z",
    "text_extraction_latest_update": "2025-10-21T08:15:42Z"
  }
}
```

---

## 📝 Action and vote logs (`action_logs.jsonl`, `vote_event_logs.jsonl`)

Every night's scrape is the whole dataset. These two files, one pair per bill, mark
what is **new**: each action or roll call is appended the first night the pipeline
sees it, and again only as a correction (a reworded action, a wording the source went
back to, a changed vote: below). They are **append-only**: lines are never edited, reordered or
removed (two exceptions, below). So:

- `git diff` of a night's commit lists exactly the bills with new activity, and the
  added lines are exactly the new entries.
- The last line per `id` is its current wording; a later line of an action id is a
  rewording or a wording the source went back to.
- "What's new since yesterday" = ids whose first line's `first_seen` is after yesterday
  (votes: any line's, since a correction is news). A later line of an action id is a
  rewording or a wording the source went back to, not a new action.

**The one exception: a vote-key relabel.** When a scraper renamed its vote keys, a one-time relabel
(`actions/format/relabel_vote_keys.py`) edits vote logs only, in one commit per repo, listed in a manifest in
`.windycivi/relabels/`. It changes `vote_event.dedupe_key` and `id` on the renamed votes' lines and nothing
else: line order and `first_seen` are unchanged. A reader that diffs a commit for new lines should skip a
relabel commit (its changed lines are not new activity). Details under the vote logs below.

**The second exception: a placeholder taken over.** When a real bill arrives in a placeholder folder (votes that
came before their bill), the lines of the folder's vote log that aren't the bill's (dated before the session's
start and before the bill's first action) are removed from it, and a log left empty is removed. They are kept,
byte for byte, in `.windycivi/errors/placeholder_votes_set_aside.jsonl`. Every other line stays as it was. See
"Votes set aside" under the orphaned placeholders below.

Written by `actions/format/utils/log_jsonl.py`; line schemas in
`actions/format/schemas/action_log.schema.json` and `vote_event_log.schema.json`.

### Fields on every line

| Field | Meaning |
|---|---|
| `id` | Stable id within the file. It is the old per-entry filename minus `.json` (e.g. `20250114T210515Z.classification.introduction.upper`), with a `~<hash>` suffix when two different entries would otherwise share it. |
| `first_seen` | When the raw scrape that first contained the entry was committed to the scraper repo (ISO 8601); on a line repeating a wording the source went back to, the night it came back. Not the formatter's run time, so a backfill from the raw history gets the right night. `null` for entries converted from the old layout with no record of when they were first seen. |
| `chamber` | Plain chamber (`upper`, `lower`, `legislature`, `executive`, …) decoded from the `~{"classification": …}` string beside it. `null` when there is none. |
| `bill_id` | The bill identifier. |

### `action_logs.jsonl`

```json
{"id": "20250131T030931Z.classification.introduction.lower", "first_seen": "2025-11-25T00:00:00+00:00", "chamber": "lower",
 "action": {"description": "H Introduced and Referred to H05", "occurred_at": "2025-01-31T03:09:31+00:00",
            "jurisdiction_id": "~{\"classification\": \"lower\"}", "session_id": "2025", "entity_type": "bill",
            "classifications": ["introduction", "referral-committee"], "related_entities": [],
            "sources": [{"url": "https://wyoleg.gov/Legislation/2025/HB0001", "note": ""}]},
 "bill_id": "HB0001"}
```

(Shown wrapped; in the file each entry is one line.) `action.occurred_at` is the
government's date. `action.sources` is the bill's official page, copied onto every
action on purpose so a log line passed around on its own always leads back to the bill.

**Same action:** same `occurred_at`, same description ignoring whitespace (some
scrapers start emitting line breaks inside descriptions), same `jurisdiction_id`.
An action already in the file is written again only when the source goes back to
its wording (below).

**Reworded actions:** when a scraper rewords an action it already published (MT,
2026-08-10: "(H) First Reading" → "(H) 1st Reading" on every past bill), the new
wording is appended under the **same `id`**, so it isn't logged as a new action.
The writer compares the bill's previous scrape (its `metadata.json`) with tonight's,
per date and chamber: when both have the same number of actions there and the
actions whose wording didn't change are in the same order, the changed ones pair
slot by slot. Otherwise the new wording is logged as a new action. No
text-similarity matching. Readers show the last line per `id` (the current
wording) with the **first** line's `first_seen`, since a rewording isn't news. An
`id` repeats only within one date and chamber.

**A wording the source goes back to** is appended again under the same `id`, so the
last line is the current wording (usa-119 H.J.Res. 223: "… Unanimous Consent." on
12-22, "… Unanimous Consent. (consideration: CR S6841)" on 12-29, the first wording
again on 12-31; one Senate action in each of 33 bills). It is written when an action
already in the file is in tonight's scrape and its `id`'s last line has another
wording that no file of the bill in tonight's scrape has. The repeated line's
`first_seen` is the night the wording came back. Both wordings in tonight's scrape
(in one file, or in two copies of the bill left by a failed scrape) add nothing, so
a night run twice adds nothing. Don't remove a repeated line as a duplicate: the
line before it would become the current wording again. A source that switches
back and forth (A, B, A, B) adds a line every night it switches,
and the bill counts as changed each time; that's intended, as the log follows the
source.

**Every bill, every night.** Each bill in the scrape is processed every night, and
every scraped action is checked against the bill's `action_logs.jsonl` (not against
`metadata.json`), so only what the log lacks is appended. (Until Nov 2026 a bill whose
action count matched `metadata.json` was skipped, which lost new cosponsors, versions
and title fixes, and missed rewordings.) `metadata.json` is rewritten from tonight's
scrape only when it changed, so a quiet night leaves it byte-for-byte untouched, with
three guards (`utils/bill_guards.py`, `merge_actions` in `utils/processing_tracker.py`):

- **(a) An empty field never replaces a filled one.** For `title`, `sponsorships`,
  `actions`, `versions`, `documents`, `abstracts`, `other_titles`, `subject` and
  `sources`, a field tonight's scrape has empty (or missing) keeps last night's value
  until it comes back. Each bill and field kept is listed in
  `.windycivi/errors/kept_empty_fields.json` (`{"<session>/<bill>": {"<field>":
  {"first_kept": …}}}`, the commit time of the scrape it was first kept on). Only the
  first night is recorded, so the file changes when a field is first kept or comes
  back, not every night it stays missing (each night prints a "Kept last night's …"
  line instead). Removed when nothing is kept. IL's scrape has had no abstracts since 2026-07-13, KY's no sponsors
  since 2026-08-20.
- **(b) Whitespace-only description changes are the same action** in `metadata.json`
  too, so the action keeps its `_processing.log_file_created`. A reworded action takes
  tonight's wording and keeps the stamp of the action it rewords.
- **(c) A field vanishing from most bills in one night is flagged.** When more than 50%
  of the bills that had a field (at least 20 bills) have it empty tonight, the run
  prints a GitHub `::warning::` and writes `.windycivi/errors/field_regressions.json`:
  a list, one entry per field, `{"state", "night", "field", "bills_lost",
  "bills_had"}`, removed on a night nothing fires. The run carries on (guard (a) kept
  the data). The threshold is `FIELD_REGRESSION_THRESHOLD`, measured on the raw
  history of eight states: real failures lose 69–100% of a field, everything else
  under 20%.

### `vote_event_logs.jsonl`

```json
{"id": "20250205T173055Z_vote_event_fail", "first_seen": "2025-11-25T00:00:00+00:00", "chamber": "upper",
 "vote_event": {"identifier": "", "motion_text": "SF0001S2002: Amendment failed", "start_date": "2025-02-05T17:30:55+00:00",
                "result": "fail", "organization": "~{\"classification\": \"upper\"}", "bill_identifier": "SF0001",
                "votes": [{"option": "yes", "voter_name": "Anderson", "voter_id": "~{\"name\": \"Anderson\"}", "note": ""}, "…"],
                "counts": [{"option": "yes", "value": 9}, "…"], "sources": ["…"], "extras": {}},
 "bill_id": "SF0001"}
```

`vote_event` is the OpenStates vote event as published (minus the scraper's `_id`
and `scraped_at`).

**Same vote:** when both carry the scraper's `dedupe_key` (Open States' own identity for
a roll call; IL's is the roll call's PDF), the same key; two different keys of one form (the same website,
or neither a URL) are two votes (IL HB 4340: two committee roll call PDFs on one day with
equal counts), while a key that changed form is a rename (NC moved `[H]-285` to the
transcript's URL) and the other rules decide. CA's key is the vote's
place on the bill's page (`#0`, `#1`...), which moves, so it is not used. NY's holds
"Vote N", the vote's place among the day's votes, and could move the same way (not seen
yet). The writer notes both risks, a key renamed on the same website (which the rule would
split) and a key that now names another vote, in `.windycivi/errors/vote_key_changes.json`
for the daily digest. A key renamed within its form by adding to it is a **likely rename**: a logged key
plus the vote's own day (`added_day`, NJ 2026-12: `…_SLA` became `…_SLA_2026-02-05`, the vote identical
or corrected in the same motion and chamber) or plus a separated part (`added_part`, PR 2026-12-29:
`…#29083` became `…#29083-0003`, the vote identical), when the old key is gone from that night's whole
scrape. It is logged as a new vote like any other key (readers read it twice), noted as `likely_rename`
there (with one summary entry per night: `more` beyond the 50 listed, and `by_rule`), and kept in `.windycivi/vote_key_renames.jsonl`: one line per pair
(`path`, `bill`, `session`, `old_key`, `new_key`, `new_keys`, `rule`, `vote`, `night` = the scrape's commit
time as `YYYY-MM-DDTHH:MM:SSZ`, `old_ids` = every id under the old key, `new_id`, `state`), never capped, expired
or removed, for a one-time relabel of the log; a pair is pending until the relabel lists its (`path`, `old_key`,
`new_key`) in `.windycivi/relabels/`. `vote` is `identical`, `differs`, or `ambiguous`: two or more of that
night's new keys could each be the old vote renamed but for the other (NJ's A4071 upper: `…_3RDG_FINAL_PASSAGE`
became both `…_2026-03-23` and `…_2026-03-23_2`, identical). An ambiguous pair has one line per candidate, each
listing every candidate in `new_keys` (otherwise `new_keys` is `[new_key]`); the relabel leaves them alone, and a
person decides which is the old vote and which a second roll call. The new line is the first line under
`new_key` whose `first_seen` is that `night`, compared as times (one file can hold both `+00:00` and `Z`
stamps); `new_id` is only a hint, since main's ids leave the key out and
a new line's id can equal an old one's (38 of NJ 222's 1,813). The one-time relabel
(`relabel_vote_keys.py`) fixes a repo's pending pairs in one commit: the old key's lines get the new key, the
new key's lines the old id (so a consumer keyed on the new id sees it change once), nothing else changes, and
`.windycivi/relabels/<UTC date>-vote-keys-<first 7 of the commit before>.jsonl` has one line per pair: `path`,
`old_key`, `new_key`, `action`, with `reason` (a code, `[a-z_]{1,40}`) and `note` (words) where they apply,
`rule`, `vote`, `night`, `commit_before`, and the scrape it was checked against (`scrape_head`,
`last_processed_sha`). `action` is `relabelled` (with `id`, `relabelled_lines`, `reided_lines`), `kept` (a
person said it is not a rename, so the new key stays its own roll call; reason `person_separate` by default)
or `declined` (the tool couldn't decide, so a person does: `ambiguous`, `old_key_two_ids`, `old_key_returned`,
`n_has_earlier_lines`, `old_id_third_key`, `chain`, `twins`, and the others in the tool's `REASONS`). A
person's `--decide` adds `decided_by: "person"` to its `relabelled` and `kept` lines, and `superseded_lines`
(the glued lines, now earlier versions of the chosen key), `superseded_reason` and `checked` to its `relabelled`
line; its `kept` lines can name a pair the renames file never noted, and a pair kept earlier with `--keep` gets no second `kept` line unless the decision gives its key a new id. Every `--apply` (a decision's too) waits while the log alone finds a likely rename the renames file never noted, on a night that neither this run's seed nor a relabel commit has replayed: seed that night first (`--seed-from`, with `--night`). A decision's `relabelled` line marks its night relabelled, so such a night is never seeded again. `relabelled` and `kept` settle a pair; a declined pair stays pending until a later manifest settles it, and a
pair's latest decline is the one in the last manifest by name. A repo gets at most one manifest per UTC day, so
names sort by time. When a person decides an ambiguous group, the chosen candidate is relabelled and each other
one kept. For a rename from before the nightly kept the renames file
(nj-222, PR), its seed replays the rename night from that night's own scrape commit through the nightly's
writer, checks it reproduces the logged lines byte for byte, and appends the pairs to the renames file in the
same commit, each line also marked `"source": "seed"` and `"scrape_commit"` (the scraper commit's sha). The seed
also writes the pairs of two opt-in rules the nightly doesn't apply (`nc_roll_call_number`,
`motion_classification_only`); they are relabelled only when the tool's `--rules` names the rule.
After the relabel, an old key the scraper sends again would be read as a vote of its own again. So once per run
the writer reads the manifests in `.windycivi/relabels/` (files named as the tool names them, in name order, so by
date): a `relabelled` line (K → N) maps K to N, every key that mapped to K then maps to N, and N is live again (a
chain K → N, then N → M gives K and N the final key M; K → N, then N → K leaves N → K); a later `kept` line (K, X)
drops K while K maps to X (a person kept it as a roll call of its own), and a `kept` line with `"settles_return": true` drops K whatever it maps to by then; a `relabelled` line with `"settles_return": true` (a returned K relabelled again) maps K to its new key's key now, so a stale return's line (K → N after N → M) doesn't make N live again. A line it logs tonight under a mapped old
key (a new vote or a correction), unless its id is one of the new key's lines' (readers read those as one vote),
is a `relabelled_key_returned` finding in `vote_key_changes.json` and one line in
`.windycivi/vote_key_returns.jsonl` (`path`, `bill`, `session`, `state`, `old_key`, `new_key`, `night` = the
line's `first_seen` as `YYYY-MM-DDTHH:MM:SSZ`, `id` = the new line's, `vote` = `identical`, `differs` or
`no_line` against the new key's newest line), one per (`path`, `old_key`, `new_key`, `night`), append-only, never
removed. The log is written as before. A return is settled only by a manifest line for the same (`path`,
`old_key`, `new_key`) with `"settles_return": true` whose `night` is at or after the return's: `relabelled` (the
old key relabelled into the new key again) or `kept` (a person kept it). A return logged again after it was
settled (a rebuild re-formats an older scrape, and the old key's lines come back) gets `after_settle`: the file
name of the latest manifest that settled it. It is open again until a settling line with `"settles_after"` equal
to that name (exact, no name ordering); a return without `after_settle` is settled only by a line without
`settles_after`. The returns file's lines are unique by (`path`, `old_key`, `new_key`, `night`, `after_settle`). The relabel tool writes those lines (relabelling a returned old key again needs `--relabel-again`, a second relabel commit on the repo, and only when every return of the key since its last settle was `identical`, every line under it is a version of the new key's vote, and its latest line still is its newest; keeping needs no flag. A `differs` or `no_line` return can only be kept or left open: naming it as the same vote, or relabelling the old key into another key whose vote it holds, is a follow-up), one per open return of the old key. The relabel's own lines never settle a
return: a return's night is a scrape's commit time, which needn't come after the rename night (a re-format of
an older scrape, or commit times out of order). A manifest, a manifest line, or a returns-file line that doesn't
read is skipped with a `::warning::`, never fatal: the night's data still gets committed.
Otherwise the same
roll-call `identifier`, day and motion when both have an identifier (the identifier alone
isn't enough: VA puts the bill's document number on every procedural entry, MT gives a
committee vote and the floor vote one id; the day, not the time, since Congress corrected a
Senate vote from 09:40 to 21:40); otherwise same `start_date`, motion, chamber and counts
(date + motion + chamber alone is not unique: PA HB 1549 had two roll calls on one motion
at the same moment). Readers apply the same rule (`vote_identity` in
`actions/govbot/src/logs_jsonl.rs`), so a correction an older writer logged under a second
id (IL's 2026-12-05 re-scrape renamed committee motions, "Executive" to "Do Pass", 7,082
roll calls) is still read once, as its newest version.

**Corrections:** when a later scrape changes a vote's substance (result, counts,
member votes), the corrected vote is appended as a new line with the
**same `id`**. The last line for an `id` is current; earlier ones are the history,
so the last line must match the latest scrape. Each bill's votes are checked once
per scrape, all together:

1. If the scrape holds the version that's already the vote's last line, nothing is
   logged. Some scrapes hold two versions of one vote (OH HB 14 as both `pass` and
   `fail`), which used to log A, B, A, B… every night (TN: 13,276 lines).
2. Otherwise a version that differs from the last line is logged (one per vote per
   night), even if it repeats an earlier version: a real revert (A → B → A) shows.

Known per-state scraper failures are treated as not scraped (`SCRAPER_FAILURES` in
`utils/log_jsonl.py`): `nd`, a voter named "Service Unavailable" or "Proxy Error"
(the site was down; an explicit list of error-page titles); `tn`, an empty roll call when the last logged version has voters. Each entry
is a stopgap for an OpenStates bug and is deleted once that's fixed.
Changes that aren't substance (source URL format, a roll-call number filled in
later, voter row order, the scraper's internal bill UUID) are not corrections.

Every vote in each scrape is checked, whatever its date. (The old formatter only
took votes newer than the newest it had seen, and its filenames let one vote
overwrite another; together they lost 23% of votes in a 14-state check on
2026-11-24.)

### The old layout and converting a repo

Before 2026-11, each bill had a `logs/` folder with one file per action or vote
(`{timestamp}_{slug}.json`, `{timestamp}.classification.{c}.{chamber}.json`,
`{timestamp}.vote_event.pass.{chamber}.json`, `{timestamp}_vote_event_{result}.json`),
plus a symlink to each under `sessions/{session}/logs/`. For a few days in Sept 2026 the formatter wrote 118 IL bills' actions
as `logs/action_logs.jsonl` instead (one old-file object per line); the converter folds
those lines in the same way. Old action files hold either
the current action shape or OpenStates' own (`date`, `organization_id`,
`classification`); both convert to the current shape.

A repo is converted in two steps, on a full-history clone:

1. `python3 actions/format/backfill_logs.py <repo> <raw-scraper-repo> --report-dir <dir>`
   replays the raw scraper repo's history (every commit to `_data/<state>/`, oldest
   first) into the two `.jsonl` files with the nightly writer's rules, each entry
   stamped with the commit time of the scrape that first held it. It writes only
   into existing bill folders (bills with no folder are listed in the report) and
   touches nothing but the two log files. The last scrape replayed is recorded in
   `<dir>/log_backfill-<state>.json`, outside the repo, so a re-run resumes instead
   of replaying a corrected vote's history twice.
2. `python3 actions/format/convert_logs.py <repo>` folds in the old files
   (idempotent; unrecognised files are kept and listed). Where an old file and a
   backfilled line are the same entry, the backfilled line stays, with the earlier
   `first_seen` of the two and the old file's id. Old entries the raw history
   doesn't have go first; an old vote whose content matches none of a backfilled
   vote's versions goes first under that vote's id, as its earliest version.

The formatter refuses to write to a repo that still has old-style `logs/` folders,
so a bill is never split across layouts.

### Where the originals are: one branch or two

Separate from the logs layout above. Each bill's `files/` folder holds the files the jurisdiction's site lists
as versions of this session's bills (mostly bill texts; some lists also hold amendments, committee reports, vote
records or letters), as the jurisdiction sent them (PDFs, XML and web pages), and the text extracted from them.
Other documents a bill only links to aren't saved yet. In an older repo it is on `main`, under the bill. A fresh repo has
`.windycivi/layout` containing `two_branch`: `main` holds the data and each bill's `substance.jsonl` and no
original, and the `files/` folders are in `refs/govbot/files` at the same paths: a ref that isn't a branch, so a
clone doesn't download it. It is only added to, never merged into `main`, and pushed before `main`. A repo has
the marker or it doesn't; extract and format stop on the ref or a pointer without it. Details: `actions/extract/utils/files_branch.py`.

**Any change to a vote's member rows is a correction, renames included** (decided
2026-11-24). On 2026-01-01 GA's scraper renamed one voter from "ISLAM PARKES" to
"PARKES" across past roll calls, which gave 756 GA votes a second line with nothing
else changed; KY's 116 corrections are its scraper dropping duplicate House member
rows (101–102 rows down to 100). The rule stays simple: what the legislature
publishes about who voted how is substance, and readers take the last line per `id`.

---

## 📅 Event (`events/*.json`)

Legislative events (committee hearings, etc.) are saved in the session's `events/` directory: OpenStates'
scraped event as the scraper wrote it, without `_id` and `scraped_at` (main.sh strips both, so a file only
changes when the event does). The schema is [`schemas/event.schema.json`](../schemas/event.schema.json),
written from usa-119's 766 events (2027-01-01). Today usa is the only jurisdiction whose scrape has events
(committee hearings, from each bill's BILLSTATUS page).

### Filename Format

```
{ISO8601_timestamp}_{slugified_name}_{name_hash}.json
```

Example: `20250611T040000Z_subcommittee_hearings_held_hr_3619_econo_d2f1ce7d.json`

The slugified name is cut at 40 characters, so it isn't unique on its own (on usa, every hearing of one
committee on one day shares it). `name_hash` is the first 8 hex characters of the SHA-1 of the event's full
`name`. So each event has its own file, under the same name every night, as long as no two events share both
date and name (none of usa-119's 766 do; two that did would share one file).

### Which session, and which bill

An event is linked through `agenda[].related_entities[]` entries with `entity_type: "bill"`: their `name`
("HR 3619"), with the spaces removed, is the bill's folder name (`bills/HR3619`). (`bill_id` is OpenStates'
pseudo id, `~{"identifier": "HR 3619"}`, not a folder name.) The event is saved under the session of the first
such bill this repo holds. An event naming several bills is saved once, under that first bill's session only
(the other bills' sessions don't get a copy).

- An event whose bill isn't here yet waits in `.windycivi/errors/event_archive/`, named like its saved file
  (date, name, hash), so the same event is one copy however many nights it waits. It is saved on the night
  its bill arrives. The run's summary counts these as "waiting for their bill".
- An event that names no bill stays in `event_archive/` too, and is counted as "naming no bill".
- An event that found its bill but couldn't be saved is listed in `.windycivi/errors/event_failed/` (tonight's
  failures only), with its error. It's counted in the run's summary and flagged with an error annotation. It
  doesn't fail the run.
- Events without a `legislative_session` (usa's have none) aren't filed in `errors/missing_session/`: the
  archive holds them until they're linked.

### Known gap: a corrected date or name leaves the old file

The file name comes from the event's date and name. If the source corrects either, tonight's event is saved
under a new name, and the old file stays, with the old date or name. Format doesn't remove it. A bill
scraped tonight doesn't mean all its events were: a jurisdiction can scrape events separately from bills, so
removing files on that guess could lose real events. Read each file's own `start_date` and `name`. Where two
files name the same bill and committee on nearby dates, the newer one may be a correction of the older.

### Example

`20250611T040000Z_subcommittee_hearings_held_hr_3619_econo_d2f1ce7d.json` (usa-119):

```json
{
  "name": "Subcommittee Hearings Held - HR 3619 - Economic Opportunity Subcommittee",
  "all_day": false,
  "start_date": "2025-06-11T04:00:00+00:00",
  "end_date": "",
  "status": "confirmed",
  "classification": "event",
  "description": "",
  "upstream_id": "",
  "location": {
    "name": "Washington, DC 20004",
    "note": "",
    "coordinates": null
  },
  "media": [],
  "documents": [],
  "links": [],
  "participants": [
    {
      "name": "Economic Opportunity Subcommittee",
      "entity_type": "organization",
      "note": "participant",
      "organization_id": "~{\"name\": \"Economic Opportunity Subcommittee\"}"
    }
  ],
  "agenda": [
    {
      "description": "Associated Bills",
      "classification": [],
      "related_entities": [
        {
          "name": "HR 3619",
          "entity_type": "bill",
          "note": "consideration",
          "bill_id": "~{\"identifier\": \"HR 3619\"}"
        }
      ],
      "subjects": [],
      "media": [],
      "notes": [],
      "order": 0,
      "extras": {}
    }
  ],
  "sources": [
    {
      "url": "https://www.govinfo.gov/bulkdata/BILLSTATUS/119/hr/BILLSTATUS-119hr3619.xml",
      "note": ""
    }
  ],
  "extras": {},
  "jurisdiction": {
    "id": "ocd-jurisdiction/country:us/government",
    "name": "United States",
    "classification": "country",
    "division_id": "ocd-division/country:us"
  }
}
```

---

## 📁 Bill Text Files (`files/`)

Extracted bill text and original source files are stored in the bill's `files/` directory.

### File Naming Conventions

| File Type          | Naming Pattern                           | Example                      |
| ------------------ | ---------------------------------------- | ---------------------------- |
| **Original XML**   | `{bill_id}_text.xml`                     | `HR1234_text.xml`            |
| **Original PDF**   | `{bill_id}_text.pdf`                     | `HR1234_text.pdf`            |
| **Original HTML**  | `{bill_id}_text.html`                    | `HR1234_text.html`           |
| **Extracted Text** | `{bill_id}_text_extracted.txt`           | `HR1234_text_extracted.txt`  |
| **Amendment PDF**  | `{bill_id}_{amendment_id}.pdf`           | `HR1234_SA123.pdf`           |
| **Amendment Text** | `{bill_id}_{amendment_id}_extracted.txt` | `HR1234_SA123_extracted.txt` |

### Extracted Text Format

Plain text (.txt) files with:

- UTF-8 encoding
- Original formatting preserved where possible
- Strikethrough text marked with `[STRUCK: text]` tags
- Inserted text marked with `[INSERTED: text]` tags (where detectable)

### Example

```
H. R. 1234

IN THE HOUSE OF REPRESENTATIVES

April 15, 2025

Mr. Smith introduced the following bill:

A BILL

To amend title XVIII of the Social Security Act to expand coverage...

Section 1. Short Title

This Act may be cited as the "Healthcare Expansion Act of 2025".

Section 2. Findings

Congress finds the following:
(1) Access to healthcare remains a critical issue...
```

---

## 🩺 Orphaned Placeholders Tracking

Monitors bills that have vote/event data but no bill metadata (data quality issue).

### File Location

```
.windycivi/errors/orphaned_placeholders_tracking.json
```

Located in the `.windycivi/errors/` folder alongside other data quality issues and processing errors.

### Schema

```json
{
  "{bill_id}": {
    "first_seen": "ISO 8601 datetime",
    "last_seen": "ISO 8601 datetime",
    "occurrence_count": "integer",
    "session": "string",
    "vote_count": "integer",
    "event_count": "integer",
    "path": "string (relative path to bill folder)"
  }
}
```

### Example

```json
{
  "HB999": {
    "first_seen": "2025-10-21T12:00:00Z",
    "last_seen": "2025-10-23T14:30:00Z",
    "occurrence_count": 3,
    "session": "103",
    "vote_count": 2,
    "event_count": 1,
    "path": "country:us/state:il/sessions/103/bills/HB999" // Relative to repo root
  }
}
```

**Chronic orphans** (occurrence_count >= 3) indicate:

- Typos in bill identifiers
- Bills referenced but not scraped
- Data quality issues from source

### Votes set aside

```
.windycivi/errors/placeholder_votes_set_aside.jsonl
```

A vote dated before its session's start (the scrape's jurisdiction file) and before its bill's first action, or
on a bill with no actions, isn't the bill's: it's a vote of another bill with the same number. IA's votes scraper
read the 2026 journals and filed 746 such votes under 2027-2028. Such a vote is kept out of the bill's
`vote_event_logs.jsonl` and recorded here instead, one line each, append-only (`utils/set_aside.py`):

| Field | |
|---|---|
| `bill` | the bill folder, from the repo's root |
| `route` | `filed` (a vote new to a real bill, tonight), `took_placeholder` (a real bill arrived in a placeholder folder: its lines from earlier nights, and tonight's correction of a vote whose earlier lines are all set aside), `folded` (a placeholder folder folded into the bill spelled differently) |
| `from` | the placeholder folder (`folded` only) |
| `reason` | `before_session_and_first_action`, `before_session_no_actions` (the bill has no actions) or `before_session_no_action_dates` (none of its actions has a date) |
| `vote_date`, `session_start`, `first_action` | YYYY-MM-DD (the vote's own date, as written); `first_action` is null for both no-action reasons |
| `night` | the run's `first_seen` exactly as format was given it: the scrape commit's time as `git log --format=%cI` gives it (ISO 8601 with the committer's offset, e.g. `+00:00`; not the `Z` form). Never null: without a stamp nothing is set aside |
| `line` | the vote log line, byte for byte, as a string |

- A version already recorded for the bill (same `dedupe_key` and substance) isn't recorded again, by any route or in
  the same batch (a version the placeholder went back to is recorded the first time; its later log line still
  leaves the log); a corrected version is, once. A vote the bill's log already has is left to the log rules.
- A cut-off line (an interrupted write) is skipped with a `::warning::` and left as it is; format never rewrites
  the file.
- The check uses what the bill has when the vote is filed. A vote set aside that comes back after its bill gains an
  earlier action, so that it now passes, is filed as new that night. Its line here stays.
- A session with no start date, or a scrape with no jurisdiction file, sets nothing aside; the run log says so
  once. A vote with no date, or one that isn't a date, stays the bill's.
- `backfill_logs.py` doesn't apply the rule. `relabel_vote_keys.py --seed-from` replays a night without it, so a
  night that set votes aside doesn't reproduce and won't seed.
- Known limit: a wrong vote dated inside the session passes.
- Surveyed 2027-01-02 on every data repo: 0 of the 98,742 votes on real bills and 0 of usa-119's 157 folded votes
  fail the rule.

---

## ⏰ Processing Metadata (`_processing`)

All processed data includes `_processing` fields to track when updates occurred.

### Bill-Level Processing

```json
{
  "_processing": {
    "logs_latest_update": "ISO 8601 datetime",
    "content_latest_update": "ISO 8601 datetime (optional)",
    "text_extraction_latest_update": "ISO 8601 datetime (optional)"
  }
}
```

- **logs_latest_update**: When log files were last created/updated
- **content_latest_update**: The last night a field the substance builder reads (title, other_titles, subject,
  abstracts, citations, versions, documents) changed from the bill as it was before the night's run, with or
  without a new action (other_titles compared without regard to order). Absent until one does. Extract
  rebuilds the bill's `substance.jsonl` when it differs from `text_extraction_from_content_update`, the one it
  recorded at the bill's last extraction
- **text_extraction_latest_update**: When bill text was last extracted
- **substance_rebuild** (two-branch repos, written by extract): the rebuild token(s) the bill's `substance.jsonl`
  was last built under (`all:<token> <state>:<token>`, from states.json's `_rebuild` and the state's `rebuild`). When
  a PR changes a token, extract rebuilds every bill of that state (or every state) once, from its originals on
  `files`, downloading nothing. A token for some sessions only (`{"*": <as before>, "222": <new>}`) is recorded with
  the session (`nj/222:<token>`) and rebuilds those sessions only; a map without `"*"` is refused. Rebuilds run
  after the run's new and changed bills. Absent while no token is set
- **substance_rebuild_failed** (two-branch repos, written by extract): the token a rebuild of this bill failed
  under (the builder failed on the bill alone, and built another bill of its session). Its `substance.jsonl`
  stays the one from before; it's an error the night it fails and isn't rebuilt again for that token. Removed when
  the bill is next built. At most 10 bills of a repo are marked under one token, over all its runs
  (`EXTRACT_MAX_MARKS`, default 10): once 10 are marked, the next bill that fails on its own stops extract, and
  the rest wait until the settings are fixed and the token changed
- **text_extraction_from_content_update** (two-branch repos, written by extract): the `content_latest_update` of
  the version last extracted (`""` if it had none). `versions-not-held` instead means a rebuild found versions in
  the bill's metadata that `files` holds no copy of: the next normal extract takes the bill down the full path
  once, tries to download them and writes the real value back. If a download fails but the bill holds another
  version, the bill counts as extracted: the missing version waits for the bill to change or the next token
- **text_extraction_unavailable** (written by extract): `{reason, checked_at, …}` when the bill's text can't be
  had (a dead link, no text layer, a placeholder page). Extract stops retrying it every run, re-checks it when the
  bill changes or the mark is 15 days old. A mark is current until a later run gets text for the bill: that run
  stamps `text_extraction_latest_update`, and a mark whose `checked_at` is earlier is out of date (in a fresh repo
  extract also removes it; in the old layout it stays). The current marks are the source: the repo's
  `.extraction_unavailable.json` lists every bill with one (`bill_id`, `reason`, `checked_at`, and
  `metadata_file` relative to the repo, sorted by path), rebuilt from all of them at each save, whichever run set
  them. With none, the file is removed

### Action-Level Processing

```json
{
  "actions": [
    {
      "description": "...",
      "date": "...",
      "_processing": {
        "log_file_created": "ISO 8601 datetime"
      }
    }
  ]
}
```

- **log_file_created**: When this specific action's log file was created

### Why Two Levels?

- **Bill-level**: Quick check if any new activity (incremental processing)
- **Action-level**: Track exactly which actions are new vs. existing

---

## 🔍 Data Validation

### Required Fields

**Bill:**

- `identifier` (must be unique within session)
- `legislative_session`
- `title`

**Action:**

- `description`
- `date`

**Vote Event:**

- `bill_identifier`
- `start_date`
- `result`

**Event:**

- `name`
- `start_date`

### Timestamps

All timestamps use **ISO 8601** format:

- `2025-04-09T04:00:00+00:00` (with timezone)
- `2025-10-21T03:26:28Z` (UTC)

### Identifiers

Bill identifiers should:

- Be normalized (spaces preserved as in source)
- Include chamber prefix (HR, S, HB, SB, etc.)
- Match source system format

---

## 📋 Field Definitions

### Common Enumerations

**Bill Classification:**

- `bill` - Standard legislation
- `resolution` - Simple resolution
- `concurrent_resolution` - Concurrent resolution
- `joint_resolution` - Joint resolution

**Action Classification:**

- `introduction` - Bill introduced
- `reading-1`, `reading-2`, `reading-3` - Legislative readings
- `committee-referral` - Sent to committee
- `committee-passage` - Passed committee
- `passage` - Passed chamber
- `executive-signature` - Signed by executive
- `became-law` - Enacted into law

**Sponsorship Classification:**

- `primary` - Primary/lead sponsor
- `cosponsor` - Co-sponsor

**Entity Types:**

- `person` - Individual legislator
- `organization` - Legislative body/committee
- `bill` - Reference to another bill

---

## 🔗 Related Documentation

- **[Incremental Processing](incremental_processing/)** - How updates work
- **[Orphan Tracking](orphan_tracking.md)** - Data quality monitoring
- **[Text Extraction](../text_extraction/)** - How text is extracted

---

## 📝 Notes

1. **OpenStates Compatibility**: These structures maintain compatibility with OpenStates schema while adding Windy Civi-specific `_processing` fields.

2. **Versioning**: This is v1 of the data structure spec. Breaking changes will be documented here.

3. **Consumers**: These structures are consumed by:

   - BlueSky bots (engagement layer)
   - AI summarization tools (intelligence layer)
   - Web apps and APIs (presentation layer)

4. **Validation**: Consider adding JSON Schema files for automated validation.

---

## 🔄 Migration Guide (v1 → v2)

### Path Changes

| Old Path (v1)                                                            | New Path (v2)                                           |
| ------------------------------------------------------------------------ | ------------------------------------------------------- |
| `data_output/data_processed/country:us/congress/sessions/119/bills/HR1/` | `country:us/state:usa/sessions/119/bills/HR1/`          |
| `data_output/data_processed/country:us/state:il/sessions/103/bills/HB1/` | `country:us/state:il/sessions/103/bills/HB1/`           |
| `data_output/data_not_processed/`                                        | `.windycivi/errors/`                                    |
| `bill_session_mapping/{state}.json`                                      | `.windycivi/bill_session_mapping.json`                  |
| `sessions/{state}.json`                                                  | `.windycivi/sessions.json`                              |
| `data_output/latest_timestamp_seen.txt`                                  | `.windycivi/latest_timestamp_seen.txt`                  |
| `data_output/orphaned_placeholders_tracking.json`                        | `.windycivi/errors/orphaned_placeholders_tracking.json` |

### Code Changes Required

**1. Update Path Builders** (`scrape_and_format/utils/path_utils.py`):

```python
# OLD:
data_processed_folder / "country:us" / "congress" / "sessions" / ...

# NEW:
repo_root / "country:us" / f"state:{state}" / "sessions" / ...
```

**2. Remove Folder Wrappers**:

- All references to `data_output/` → repo root
- All references to `data_processed/` → repo root
- All references to `data_not_processed/` → `.windycivi/errors/`
- Move `bill_session_mapping/{state}.json` → `.windycivi/bill_session_mapping.json`
- Move `sessions/{state}.json` → `.windycivi/sessions.json`
- Move `latest_timestamp_seen.txt` → `.windycivi/latest_timestamp_seen.txt`
- Move `orphaned_placeholders_tracking.json` → `.windycivi/errors/orphaned_placeholders_tracking.json`

**3. Standardize Federal Naming**:

```python
# OLD:
is_usa = state_abbr.lower() == "usa"
if is_usa:
    path = ... / "congress" / ...

# NEW:
# No special case! Federal is just another state
path = ... / f"state:{state_abbr}" / ...
```

### Migration Steps

1. **Update `path_utils.py`** - Remove special `congress` handling
2. **Update action inputs** - Change `--git-repo-folder` expectations
3. **Update all file I/O** - Point to `.windycivi/` subfolder structure
4. **Update GitHub Actions** - Ensure `.windycivi/` is committed each run:
   ```yaml
   - name: Commit changes
     run: |
       git add country:us/ .windycivi/
       git commit -m "Update legislative data"
   ```
5. **Update documentation** - All examples use new paths
6. **Migrate existing repos** - One-time path restructure
7. **Update caller workflows** - Point to new root structure

### Critical: Git Workflow for `.windycivi/`

**Every GitHub Action run must:**

1. **Pull** `.windycivi/` at start (get latest session mappings, timestamps)
2. **Update** files during processing (sessions, mappings, timestamps)
3. **Commit** `.windycivi/` at end (preserve for next run)

**Example workflow step:**

```yaml
- name: Commit processed data
  run: |
    git pull origin main  # Get latest .windycivi/ metadata
    git add country:us/ .windycivi/
    git commit -m "📊 Update legislative data - $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    git push origin main
```

**Why this matters:** Without committing `.windycivi/`, incremental processing breaks - the pipeline forgets what it processed and re-does everything!

### Backward Compatibility

**Breaking change:** Existing state pipeline repos will need to:

1. Reorganize directory structure (git mv)
2. Update any scripts that reference old paths
3. Update `.gitignore` if it references `data_output/`

**Suggested approach:**

- Implement in new state pipelines first
- Migrate existing pipelines one at a time
- Keep v1 structure documented for reference

---

## 📐 Complete Structure Reference

### v2.0 Structure (Simplified)

```
{state}-data-pipeline/
│
├── .github/workflows/              ← GitHub Actions
│
├── country:us/state:{state}/sessions/{session}/
│   ├── bills/{bill_id}/
│   │   ├── metadata.json           ← Main bill data
│   │   ├── action_logs.jsonl       ← Actions (append-only, one per line)
│   │   ├── vote_event_logs.jsonl   ← Roll calls (append-only, one per line; exceptions: relabels/, a placeholder taken over)
│   │   └── files/*                 ← Bill text (PDF, XML, extracted)
│   └── events/*.json               ← Committee hearings
│
└── .windycivi/                     ← Pipeline metadata (MUST commit!)
    ├── errors/                     ← All errors & quality issues
    │   ├── missing_session/
    │   ├── text_extraction_errors/
    │   ├── event_archive/
    │   └── orphaned_placeholders_tracking.json
    ├── bill_session_mapping.json   ← Flattened (state-specific repo)
    ├── sessions.json               ← Flattened (state-specific repo)
    └── latest_timestamp_seen.txt
```

### What Goes Where?

| Data Type                | Location                                                | Committed? | Purpose                             |
| ------------------------ | ------------------------------------------------------- | ---------- | ----------------------------------- |
| **Bills, votes, events** | `country:us/state:{state}/`                             | ✅ Yes     | Legislative data                    |
| **Extracted text**       | `country:us/.../bills/{id}/files/`                      | ✅ Yes     | Bill text                           |
| **Processing errors**    | `.windycivi/errors/`                                    | ✅ Yes     | Debugging, quality monitoring       |
| **Session mappings**     | `.windycivi/sessions.json`                              | ✅ Yes     | Required for incremental processing |
| **Timestamp tracking**   | `.windycivi/latest_timestamp_seen.txt`                  | ✅ Yes     | Prevents reprocessing               |
| **Bill-session links**   | `.windycivi/bill_session_mapping.json`                  | ✅ Yes     | Maps bills without session metadata |
| **Orphan tracking**      | `.windycivi/errors/orphaned_placeholders_tracking.json` | ✅ Yes     | Data quality monitoring             |

**Everything is committed to git** - no local-only files. This ensures the pipeline can resume from where it left off.

---

**Version:** 2.0 (Planned)
**Last Updated:** 2025-10-21
**Part of:** [Windy Civi](https://github.com/windy-civi) ecosystem
