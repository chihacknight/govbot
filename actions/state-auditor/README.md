# State auditor (stage A)

Once a day it reads what every running scraper did and writes two things:

- **a daily log**: what each scraper did (updated, not updated and why, failed, still running), new bills,
  time through the proxy, heads-ups, and the auditor's own health. It's also the heartbeat: a missing one
  means the auditor didn't run.
- **"needs you"**: only when something new needs action (a scraper that stopped updating, failing runs, a
  run stuck over a day, a schedule that stopped), plus a summary every Sunday.

It never changes a scraper, a data repo or `jurisdictions.yml`. Its code is here (public, reviewed in PRs);
it runs from the private repo `govbot-data/auditor`, which holds its settings, its state and the two issues.

**The limit, printed in every message:** it catches what *we* lose (runs, updates, bills), not what the
OpenStates scraper never collects (we run its code, so its gaps are ours). A quiet line means "no problem
this auditor can detect", never "verified".

## What it reads (all public; the calling repo's own token)

| Input | Where | Used for |
|---|---|---|
| Which repos run | `actions/pipeline-manager/jurisdictions.yml` on `main`, through `jurisdictions.py`'s `load_pairs` | Session pairs and the old repos with `status: manual`; `schedule: manual` = on demand; `runner:` |
| When each should run, and whether it can | Each scraper repo's live `openstates-scrape.yml` and the workflow's `state` | The expected cron (a difference from `jurisdictions.yml` is a health line); `disabled_inactivity` (GitHub switches a public repo's schedule off after 60 days without activity) |
| What each run did | Runs and jobs of `openstates-scrape.yml` | Scheduled or manual, conclusion, start/finish, runner (`ida-*` = Ida) |
| Did it update the data | Each run's `audit-summary-…` artifact (kept 30 days) | See below |
| Fallback | `.windycivi/warning_history.json` | Only without an artifact, and only when one run finished that UTC day (it keeps one entry per day) |
| New bills | The data repo's `.windycivi/latest_timestamp_seen.txt` (`new_bills_seen`) and its `format.yml` runs | A day without an entry is "no new bills (format ran)" only if format ran |
| Format red | The same `format.yml` runs (3 days back); for a newest run that failed, its failed jobs' failure annotations (2 calls) | See "Format red" below |
| No bills | The newest finished `extract-text.yml` run (1 call); when it failed, its failure annotations (2 calls) | See "No bills" below |
| Likely vote-key renames | The data repo's `.windycivi/vote_key_renames.jsonl` (format's, #684) and the relabel manifests in `.windycivi/relabels/` | See the rules below. 1 call for a repo without the file; with it, 1 more for the listing and 1 per manifest (at most 200; 20 MB a file, 50 MB a repo) |
| Old vote keys back after the relabel | The data repo's `.windycivi/vote_key_returns.jsonl` (format's, #699) and the same relabel manifests | See the rules below. 1 call for a repo without the file; with it, the manifests the renames read already read, never read again (without a renames file, 1 for the listing and 1 per manifest). Same limits, the returns file counted in the repo's 50 MB |
| Per-state settings | `audit-settings.yml` (this folder has the starting copy) | See `settings.py`: `KNOWN_SETTINGS` lists every setting; frozen for 2027 (below) |
| What it knew yesterday | `state.json`, committed by the calling workflow | Each run judged once; open items and when they started |
| Patched and local scrapers | `jurisdictions.yml`'s `patch:` and `local_reason:` (through `load_pairs`) | The weekly "Patched scrapers" section and its items, below |
| Our fix upstream | For a session at stage running-patched, upstream or watching: its `our_pr` (state, merged); once merged, the newest successful run of openstates-scrapers' `docker.yml` (it tags `openstates/scrapers:latest` on every push to main) and whether its commit contains the merge; the files our fix changed (`base_upstream...fix_commit` in the fork) and, until the PR is merged, whether upstream main changed any since `base_upstream`; whether the data repo has `PROVENANCE.md` | About 5-7 calls a day per session; a read that fails is "not checked" in the section and keeps that fact's items open |

## How a run is read

1. Still going, finished, scheduled or manual, which runner.
2. Its summary: **updated** = `source` "Fresh scrape" and `failure_type` `NONE`. Anything else is "not
   updated", with the reason in plain words. Bill numbers come from `distinct_bills_before/after`.
   `bills`/`vote_events`/`events` are sometimes null ("counts not recorded", never 0). `status` says
   "✅ Success" even on a fallback, so it's never used; `content_change`'s guesses ("likely out of session")
   and `insertions`/`deletions` (changed lines, not bills) are never printed.
3. Skipped bills inside a success: the "Bill X did not scrape due to the page scraping error" lines in
   `errors` (only the first 5 are kept, so more is flagged), plus `skipped_items`.
4. A run that concluded "failure": its failed job's log is read (one API call per failed run) and the
   **last exception line** is kept (`cause.py`), e.g. `scrapelib.HTTPError: 429 while retrieving https://…`.
   Only the failed step's lines are read (by the step's start and end in the jobs API), so a traceback
   another step caught and logged is never the cause. One caught inside the failed step itself still could be.
   A failed job with no failed step (e.g. the runner lost contact mid-job) says so, and its log isn't searched.
   The daily log shows that line as code, so markdown never changes it. No exception in the log: the step that failed. Log not read: "failed
   before recording a result (log not read: why)", never a guess. A failed run with no failed job (one
   cancelled, e.g. by timeout-minutes) says so: there's no log to read. The failure counts in its state's streak at
   once, and is shown once. A read that failed (a timeout, a reset connection, a rate limit) is tried again
   on each audit for 48 h, and only its cause is refreshed; a log that's gone (404, 410) or refused (401,
   403) isn't read again. (Tested 12-10: the auditor's GITHUB_TOKEN, with this workflow's permissions, reads
   job logs in the scraper org.)
5. No summary: a failed run is described by its log as above; otherwise `warning_history.json` as
   above, or **unknown**. Unknown is never "fine" and never "not updated": it doesn't count toward a streak,
   and 3 in a row are their own item ("no readable result").

## The rules

- **Streaks count scheduled runs only.** A same-day manual rerun replays that day's cached pages, so it can
  look like a success while the site still refuses us. Manual runs are listed, never counted.
- Counted by runs, not calendar days: GitHub created some scheduled runs up to 23 h late (Dec 2026), and a
  day without a run neither adds to a streak nor resets it.
- **Needs you:** 3 scheduled runs in a row not updated, or failed; a run queued or running over 24 h ("Ida
  offline? …" as one line for everything waiting on a self-hosted runner); no scheduled run for over 54 h
  (over 30 h: a daily-log line); a schedule switched off by GitHub. For a schedule longer than daily the 54 / 30 h
  count from when its next run was due, read from its own cron (the live workflow's, else `jurisdictions.yml`'s):
  CA 2025-26 runs monthly (`3 7 2 * *`, #595/#596), so it's late only 30 h after its slot (the line says when it
  was due), not after 54 h. `run_interval_hours` sets the interval instead, only for a cron that can't be read; a
  cron that can't be read without it keeps the daily limits, so it's never hidden.
- **Format red** (#722's review, S2). Format goes red on a night when its runs since the last audit (at least the
  last 24 h) all failed; the daily log's bills line says "format failed: X", a never-formatted repo too (it used to
  read "no new-bill record yet", the same as a normal first night). Needs you:
  - a repo **never formatted** (no `latest_timestamp_seen.txt`) at once: "ND 70: the first format of <data repo>
    failed". #722 holds a new repo's first load while its scrape is incomplete and goes red after 48 h with
    `::error title=First load waiting::`; the item then says the first load waited more than 48 h and asks for a
    scrape by hand. Any other failure shows its first failure annotation (ours before GitHub's "Process completed
    with exit code"), in a code span;
  - a **formatted** repo on its second red night in a row ("format of <data repo> failed 2 nights in a row"); one red
    night is the daily-log line only. A day counts as green when a run that day succeeded;
  - on-demand pairs too (FL's), when a format run exists since the last audit.
- **No bills** (#722's `::error title=No bills::`, written by extract's `no_bills.sh` in the `extract-text.yml` run):
  format has run (its marker holds a sha) but the repo has no bills. That usually means a wrong session id filed every
  bill under `.windycivi/errors/wrong_session/`, so it's a Needs-you item whether the repo had bills before or never
  (a never-formatted repo with no bills is a green no-op in extract). One item per repo, `no_bills:`, linked to the
  newest finished extract run, with "check .windycivi/errors/ (wrong_session/ means a wrong session id)"; it clears
  when the newest run isn't that red. Only that exact title, and never part of the format fleet item. Read: the
  newest finished extract run (1 call), and its failure annotations only when it failed (2 calls).
  One item per repo, `format:`, with the newest red run as its evidence and the first red run as its start; it
  clears with the next green night. A night without a format run, one still running, or runs that couldn't be read
  keep it as it was.
  A night red on `fleet_min_states` (3) repos or more at once is ONE fleet item instead: "Fleet: format failed on N
  repos on the same night (GitHub or format itself, not the scrapers): A, B, C and N more", linked to the newest red
  run. #722's "First load waiting" isn't counted (that red is about the scrape): each such repo always gets its
  own item with the hand-start advice. The fleet's repos' own items aren't opened then; one already open stays as
  it is. A new fleet item's key and start are the first of the nights in a row with that many red repos (UTC days,
  from the 3 days of runs read), so an audit days late finds the same item as daily ones; while it's open and the
  night is still a fleet night, it keeps its key and start, however long the outage. It clears on a night under that count with a green run somewhere (with none
  green, nothing was formatted anywhere, so it's kept). An annotation shown in an item is capped at 80 characters
  in a code span, as the rename checks' values are (it comes from a log).
- **Listed, not created yet:** a pair in `jurisdictions.yml` whose scraper repo doesn't exist on GitHub yet is one
  daily-log line ("Listed, not created yet: AK 35"), not four "Couldn't read … 404" lines. It's no failure and
  opens nothing; an item it had stays as it was. Only the workflow's 404 makes the auditor ask whether the repo
  exists (1 more call), so a 404 inside a repo that exists is still named in "Couldn't read".
- **Fleet:** 3+ **states** failing on the same day **with the same cause** is one fleet item (3 days in a row
  → needs you). Only a confirmed shared cause (one that names an exception) keeps those failures out of the
  states' streaks; failures grouped without one (unread logs, the same way of failing) still count in each
  state's streak, so an unconfirmed grouping of any length opens per-state items as well as the fleet item (Tamara,
  12-10: AK 34, NY 2025-2026 and WI 2025 each failed 3 days in a row and no item opened). The cause is the exception's class plus, for
  HTTP errors, the status and the site (`scrapelib.HTTPError 429 www.akleg.gov`), otherwise the message with
  URLs, numbers, memory addresses, temp paths and scraper names taken out; with no exception, the failed step. Only a cause that names an
  exception is "the same error … one fleet problem". Runs failing the same way without one (no exception in
  the same step, stuck, cancelled, timed out, the same failure type) are grouped too, but the line says "the
  same way … a shared cause isn't confirmed". A 407 (proxy
  authentication) and any requests `ProxyError` (through a CONNECT proxy: "Tunnel connection failed: 407") are
  our proxy's answer, so they're keyed without the site: a dead proxy is one fleet problem. The line is kept
  whole for the key (up to 2000 characters) and cut to 200 in the daily log.
  The same 403 or 5xx from 3+ states' different sites on one day could be the sites or could be us (runner
  addresses, the proxy): the daily log says "Same error, different sites … possibly one cause on our side, not
  confirmed", and each still counts in its own state's streak. Failures with different
  causes on the same day are each their own state's problem and count in its streak; the daily log says
  "N repos failed on <day>, each for its own reason" only when every cause is known and no two states share
  one; otherwise it says "not shown to be separate either" and names the unread logs, the causes shared
  below 3 states, or the same status from different sites. (12-08: AK 34, NY 2025-2026 and WI 2025 were wrongly
  called one fleet problem: two different sites' 429s and New York's API change.) Two repos of one state
  sharing a cause (MO 2025 and 2025S1) are one state, not a fleet. Runs whose logs weren't read, including
  failures saved before causes were read, are "log not read": grouped by day, as before, and the line says the
  shared cause isn't confirmed. The old fleet item (`fleet:failing`) carries on as that cause's item with its
  start date; when it closes because the newer failures have their own causes, the daily log says so. Every repo missing the same day (within 24 h; GitHub dropping a day)
  is one daily-log line, never needs you.
- **Heads-up** (daily log): the same bill skipped 3 scheduled runs in a row.
- **Likely vote-key renames** (format, #684): the scraper renamed a roll call's key (NJ added the vote's day, PR a
  `-000N`), so format logged the same vote again under the new key and readers read it twice, until a one-time
  relabel of that repo (#688) on Tamara's OK. Each manifest line (`<YYYY-MM-DD>-vote-keys-<commit7>.jsonl`) has an
  `action`: `relabelled`, `kept` (a person decided it's no rename: the new key stays a roll call of its own) or
  `declined`. A kept or declined line has a `reason` code (kept's default is `person_separate`); a relabelled line's
  isn't read, nor any other field (a note, ids, commits). Each pair (path, old_key, new_key) in the renames
  file is one of:
  - **done**: a `relabelled` or `kept` line lists it (either wins over a decline, in any manifest and any order);
  - **pending**: no manifest line lists it and it isn't ambiguous: a relabel OK is waiting;
  - **for a person to decide**: only declined lines list it (counted under the last reason in manifest order:
    manifests by name, so by the date in it, two of one day by the commit part of the name; lines in file order),
    or it's `ambiguous` (two or more new keys could be the one old vote; one line per candidate). An ambiguous group
    (path, old_key, night) is done only when every candidate is relabelled or kept; until then its open candidates
    count as pairs, so pending, done and a person's add up to the pairs in the file.

  Each reason is posted in plain words: "where the old key named two roll calls", "in 1 ambiguous group, where two
  new keys could be the one old vote", and words for each of #688's other codes; a code without words shows as
  written in backticks. At most 5 reasons are named (the most pairs first), then "and N other reasons".
  One item per repo: while any pair is pending, "NJ 222: 12 likely vote-key renames … a relabel OK is waiting", with
  the pairs for a person named apart ("; 7 more for a person to decide (5 where the old key named two roll calls;
  2 in 1 ambiguous group, where two new keys could be the one old vote)"); with only those left, its own item that
  never asks for a relabel OK ("NJ 222: 7 likely vote-key renames for a person to decide (…); 1,806 of 1,813
  relabelled", "relabelled or kept" once any are kept), so plain pairs coming back after that post as new or "Back".
  Its link goes to `relabels/` once any manifest exists, else to the renames file; its check names only the sources
  that apply (the declined lines, the ambiguous groups). Rules are posted as code (`` `added_day` ``). It's posted
  with the oldest night as its start and, as every item, keeps its first start while it's open; the same pairs the
  next night are the same item, and a manifest covering some lowers the count. It clears only when none is left;
  back within 2 runs is "Back". No renames file and no item open is nothing; no `relabels/` folder is no manifests.
  A line that isn't what format or the relabel writes (a `rule` or `reason` outside `[a-z_]{1,40}`, a `vote` outside
  identical/differs/ambiguous, an `action` missing or other than relabelled/kept/declined, a kept or declined line
  without a reason code, a night that doesn't read), a
  failed read, over 200 manifests, a file over 20 MB or the renames file and manifests together over 50 MB (checked
  from the listing's sizes before any manifest is downloaded, and again on each read, which stops past the limit),
  or the renames file gone while an item is open (it's never removed, so that's no
  relabel) is named in "Couldn't read" and keeps the item as it was. Errors give line numbers and values cut to 40
  characters inside backticks. A `.jsonl` in `relabels/` named otherwise is named there too (the first 5, then "and
  N more") and isn't read, so it can never clear pairs.
- **Old vote keys back after the relabel** (format, #699): after a relabel, the scraper logged a roll call under its
  old key again. Each line of `.windycivi/vote_key_returns.jsonl` is one return (path, old_key, new_key, night),
  with `vote` `identical` or `differs` (against the new key's newest line) or `no_line` (the new key has none). For
  a key relabelled twice (K→N→M) the return names the last key, M. A return is **settled** only by a manifest line
  in `relabels/` for the same (path, old_key, new_key) as written, marked `"settles_return": true` (JSON true; a
  string or 1 isn't), `relabelled` or `kept`, whose `night` is the return's or later (agreed with format fixes on
  2027-01-01; #699's DATA_STRUCTURES.md says the same). The relabel's own lines carry no `settles_return` and never
  settle a return: a return's night is a scrape's commit time, which needn't come after the relabel's. A manifest
  line without a night that reads settles nothing. A return the writer noted after it was already settled (an old
  scrape formatted again) carries `"after_settle"`: the settling manifest's name (named like a manifest, or it's
  refused). It's settled only by such a line that also carries `"settles_after"` equal to it, an exact match, with
  no ordering of names; a return without `after_settle` only by a line without `settles_after`, and a
  `settles_after` that isn't a string settles nothing (agreed with format fixes on 2027-01-01, "settles_after: exact
  match"). A return is (path, old_key, new_key, night, after_settle), a missing one a value of its own; its example
  adds "again after the settle in `<manifest>`". Open returns count per key (path, old_key, new_key), however
  many nights it came back on. It's "the same vote" only when every open return of it (every one since its last
  settle) was `identical`, as #702 relabels a key again only then; otherwise "different" when any was `differs`,
  else "nothing under the new key to compare" (`no_line`). While any key is "different", the check adds that a
  "different" can also be the same vote as an earlier version of the new key's roll call (corrected later), so
  before keeping one a person compares it with the new key's earlier lines in the bill's vote log (keeping the same
  vote records it twice; #702's report names such a key `new_key_changed_since`). One item per repo,
  `vote_key_returns:`, while any key is open: "NJ 222: 3 old vote keys came back after the relabel, for a person to
  decide (2 the same vote, 1 different)" (`no_line` reads "nothing under the new key to compare"), with
  up to 5 keys in code spans in its check, each with its full night stamp. It never asks for a relabel OK. It's
  posted with the oldest open night as its start and, as every item, keeps its first start while it's open; it
  clears when every return is settled.
  No file is nothing; a line without path, old_key, new_key, night or vote, a vote outside those three, or a night
  not in `YYYY-MM-DDTHH:MM:SSZ` is named in "Couldn't read" and keeps the item as it was, as a failed read or the
  file gone while the item is open does (it's never removed). The manifests are read once per repo: the renames
  read's are used as they are (one that failed there fails here, never read again); a repo without a renames file
  lists and reads them here, and names misnamed ones the same way. Lines end at "\n" only, and a missing last
  newline reads the same. Only this file is read: the errors file's `relabelled_key_returned` findings are the same
  returns, kept 7 nights, and the jsonl holds every one, settled or not.
- **Patched scrapers** (`jurisdictions.yml`'s `patch:`: our fix of an OpenStates scraper runs until upstream
  releases it; each stage move is Tamara's edit to that file). Checked daily; the section is in the Sunday summary only, with each session's
  stage, days in it, whether it's checked, the PR, the patched files and PROVENANCE.md, and a "Staying local" line from
  `local_reason`. Needs you only when there's something to do (Tamara, 12-30):
  - **ready for upstream**: stage running-patched whose entry records it as **checked** (Tamara, 2027-01-01; it
    replaced 3 clean days): `checked` (the date), `checked_commit` and `checked_notes` (the written expectation and
    the runs). That's judged by hand: it ran in the live pipeline and the case it fixes occurred, the output matched
    the expectation, and a second run changed nothing new (a live run, scheduled or started by hand). The auditor can't tell, so it only reads the
    record: ready while `checked_commit` is `fix_commit` (either abbreviated); once `fix_commit` moves on, the section
    says ⚠️ check it again (or move `checked_commit` if the fix's code is the same), and it isn't ready;
  - **ready to go back**: our PR merged and in `openstates/scrapers:latest`;
  - **rebase**: upstream changed a file under our fix since `base_upstream` (until our PR is merged);
  - **a PR closed without merging** (rework it, or stay on our image without a PR: `stage: upstream`), and **no `PROVENANCE.md`** (the README's
    notice links it);
  - **left at back**: at stage back over `patch_back_days` (7) days (one compared run, then delete the entry).
  Each clears when the entry changes (the stage moves, `base_upstream` moves past the change, `our_pr` changes).
  A patch fact that wasn't read is also named in the daily log's "Couldn't read" line.
- **Needs you** is only what needs fixing now (Tamara, 12-10). An item that clears leaves it: the daily log names
  it that day ("Cleared: …", never in Needs you; "cleared", since the auditor can't tell who fixed it), and the
  Sunday summary lists it under "Cleared this week". One item per problem until it clears; back within 2 runs (or its
  repo checked again within 14 days) = the same item, posted again as "Back: …" with when it came back and when
  it first opened. Items open over 30 days are "known ongoing" in the Sunday summary.
- Every threshold is a setting (`settings.py`), overridable per group/state/session in `audit-settings.yml`
  with a `why`; a non-default value is named in the line it changes.

### Frozen for 2027

The settings the judge decides "late" with are frozen for the 2027 test period (build plan, "Before 2027: freeze and
check"), as the 2026 held-out test froze `frozen-settings.json` before it scored:

- **What:** every setting's code default (`KNOWN_SETTINGS`, with `run_interval_hours` 0: schedules read from their
  cron), the settings file as read (the runner groups, the territories' `quiet_days` 45 (GU, VI) / 21 (MP), VI's
  second count), and the judge's own limits (`IDA_CLOCK_DAYS` 2, `RETRY_HOURS` 48). Comments, key order and `why`
  wording don't count. The whole set is in `frozen-settings.json`.
- **sha256:** `b98711df8e7f2ed98cf305c5ff1f23569d7fac94096e377a0fa9d14427b1729d` (`settings.FROZEN_SHA256`), frozen
  2027-01-02T04:52:04Z UTC. The live `audit-settings.yml` in `govbot-data/auditor` read the same that day.
- **Checked:** a test fails when any of them changes without the file and the hash changing with it, and the daily
  log's health line says "settings aren't the frozen 2027 set" when the live file isn't this set.
- **Changing it means a new test period:** 2027's scores then count from the change, not from January. Regenerate
  with `python3 settings.py freeze audit-settings.example.yml`, update the hash here, and say so in the PR.
- **Not in it:** PA's and NE's longer waits and the per-state `unchanged` / `no_scrape` limits from the 2026
  replay belong to checks this auditor doesn't have yet (stage C); `quiet_days` is read and frozen but not used yet.
  Each pair's cron isn't in it either: it lives in `jurisdictions.yml` (and the live workflow), and it decides when a
  pair is late, so moving a pair from daily to monthly changes its limit while the hash and "settings OK" stay the same.

### Known limits of failure causes

Left as they are (third review of #464); each errs towards splitting a cause or saying less, not towards
claiming a shared one:

- **A 3-digit number next to a URL is read as an HTTP status.** `ValueError: expected 100 rows from
  https://x.gov/a` is keyed `ValueError 100 x.gov`. The same error with another count is a different cause.
- **`startup_failure` and `action_required` runs say "log not read".** They count as failed, but only
  runs that concluded `failure` have a job log read, so these show "failed before recording a result (its
  log wasn't read)" rather than what stopped them.
- **The migration's closing message stays with the old fleet item.** The item moved from `fleet:failing`
  keeps its `migrated_from` mark. If it stays open (unread logs keep grouping) and closes much later for
  another reason, the daily log still says it grouped failures by day before their logs were read.

## Running it

```
python3 auditor.py run --settings audit-settings.yml --state state.json            # dry run: prints, posts nothing
python3 auditor.py run ... --post --repo govbot-data/auditor                        # posts, then replaces state.json
python3 auditor.py run ... --audit-time 23:37 --started-by backup                   # skips a day already posted
python3 auditor.py judge --facts audit-out/facts.json --settings ... --state ... --now 2026-12-05T20:00:00Z
```

A first run (no `state.json`) reads the last 7 days (`FIRST_RUN_DAYS`), a later one from 3 days before
the last post. The log never shows a quiet result for an input it couldn't read: that section says
"not checked" (an unreadable `jurisdictions.yml` makes every section say so, and keeps the open items open).

The workflow in `govbot-data/auditor` (`.github/workflows/state-auditor.yml`). It posts once a day, at a
fixed time (Tamara, 12-10):

- **Ida is the clock.** Ida's timer starts the workflow at 23:37 UTC (`ida/start-audit.sh` in that repo, with a token
  that can only start its workflows). The job runs on GitHub's runner. 23:37 is after nearly every scrape: of
  the 144 scheduled scrapes 12-03 → 12-09, 99% had finished by 22:24 and the last at 23:54 UTC. The crons say 04:00–08:00
  and 14:00, but GitHub created the runs about 10 h late. A scrape still running is judged at the next audit.
- **GitHub's schedule is the backup** (cron 23:47; GitHub often creates scheduled runs hours late). It skips a day
  that already posted (`audit_day` in `state.json`). When it runs the audit, the daily log says so and whether
  Ida started a run: "Ida didn't start it", or the runs started by hand that didn't post, with their links.
- **Each run is that day's audit** (`--audit-time`): a backup on Monday morning is Sunday's, with Sunday's
  weekly summary, and the headings say "audit run 12-14 10:02 UTC". The weekly is posted once per Sunday
  (`weekly_for`) and covers the time since the last one (`weekly_at`; the last 7 days if there's none).
- **When Ida's start stops** (its token expires, the timer or Ida is down), the backup runs the audit every day.
  After 2 such audit days in a row (`backup_days`) Needs you says "The audit wasn't posted at its fixed time for
  2 days in a row" (Ida didn't start it, or its run didn't post); Ida's next post clears it, and so does a run
  without a fixed time (the fixed time turned off).
- "Format didn't run" looks at the format runs since the last audit (at least the last 24 h), so a run
  between two audits more than 24 h apart isn't missed.
- Started by hand, it always runs: a dry run unless "post" is ticked.

```yaml
name: State auditor
# The daily log and "needs you" items for the running scrapers (stage A). The code is public, in
# chihacknight/govbot actions/state-auditor; this repo holds its settings, its state and the two issues.
#
# A fixed time (Tamara, 12-10): Ida starts this workflow at 23:37 UTC (ida/start-audit.sh); Ida is only the
# clock, the job runs on GitHub's runner. GitHub's own schedule is the backup: it skips a day that already
# posted, and when it does run the audit the daily log says whether Ida started one.
on:
  schedule:
    # The backup. GitHub creates scheduled runs late, often by hours. The cron must be after 23:37, or a run on
    # time would check the day before. The audit time is AUDIT_TIME below.
    - cron: "47 23 * * *"
  workflow_dispatch:
    inputs:
      post: { description: "Post to the issues (otherwise a dry run)", type: boolean, default: false }
      started_by: { description: "'ida' for Ida's daily start: posts, and skips a day already posted", type: string, default: "hand" }
permissions:
  contents: write   # commit state.json
  issues: write     # comment on the two issues
  actions: read     # the backup checks whether Ida started a run
concurrency: state-auditor
env:
  AUDIT_TIME: "23:37"   # UTC; Ida's timer (ida/govbot-auditor-start.timer) must say the same
jobs:
  audit:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          # The newest state.json, not the commit this run was queued at: a backup that waited behind Ida's
          # run must see that it posted, or it posts the day again.
          ref: main
      - uses: chihacknight/govbot/actions/state-auditor@main
        with:
          post: ${{ github.event_name == 'schedule' || inputs.started_by == 'ida' || inputs.post }}
          audit-time: ${{ env.AUDIT_TIME }}
          started-by: ${{ github.event_name == 'schedule' && 'backup' || inputs.started_by }}
      - name: Keep the dry run's output
        # A skipped day has no output.
        if: always() && hashFiles('audit-out/**') != ''
        uses: actions/upload-artifact@v4
        with:
          name: audit-out-${{ github.run_id }}
          path: audit-out/
          retention-days: 14
      - name: Commit state.json
        run: |
          # state.json is written only after a successful post: a dry run before the first post has none.
          if [ ! -f state.json ]; then
            echo "No state.json (nothing posted yet): nothing to commit."
            exit 0
          fi
          git config user.name "github-actions[bot]"
          git config user.email "github-actions[bot]@users.noreply.github.com"
          git add state.json
          if ! git diff --cached --quiet; then
            git commit -m "Auditor state $(date -u +%F)"
            # Already posted: if main moved during the run, rebase and retry, or the backup would post the day again.
            for try in 1 2 3; do
              git pull --rebase --quiet origin main && git push && exit 0
              echo "push failed (try $try)"; sleep 10
            done
            echo "::error::Posted, but state.json wasn't saved: the next audit will post this day again."
            exit 1
          fi
```

## Tests

`python3 test_state_auditor.py` (offline). `fixtures/history.json` holds every run of the
running scraper repos 2026-09-25 → 12-05 with their summaries and warning histories (fetched read-only), and
the tests replay it day by day: VI, GU and PA reach "needs you" by their third stale run in October; the
Oct–Nov outage is one fleet item plus each state's own item (its logs weren't read, so the cause isn't
confirmed); the day GitHub dropped in December is one line; DC's three fallbacks on 12-01/03/04 bring its
item back, posted as "Back". Hand-made facts cover stuck runs, Ida offline, missed runs, a switched-off schedule,
skipped bills, settings mistakes and new bills. `./render-snapshots.sh` writes the messages of four replayed
days to `__snapshots__/` (checked in CI).
