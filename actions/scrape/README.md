# OpenStates Scraper

We purposely don't run the snapshots as a test because we don't want live data here.

## Which session and which scrapers

- **`session`** (input, e.g. `90R`, `2025_26`): passed to every scraper as `session=<id>`. Empty
  means whatever OpenStates' code marks "active", which silently drops a session once it stops
  being active. A per-session repo always sets it (pipeline-manager config `scrape_session`; a
  manual run can override it). OpenStates still needs the state to have *some* active session.
- **`scrapers`** (input, e.g. `bills votes`): empty means `bills`. CT, IA, KS, MA, MD, NM, OR, PR
  and TX keep roll calls in a separate `votes` scraper; without it their scrapes have no votes.
  CA runs only its own bills path (`scrape-ca.sh`).

Both are recorded in `scrape-summary.json` and the release manifest. Offline test (fake docker):
`bash test_scrape_args.sh`.

## The runner's IP address

The scraper image prints the runner's IP address on two "external IP" lines at the start of
every run through its usual entrypoint (CA's runs skip it today), and on a proxy run urllib3's
"Unverified HTTPS request" warnings and connection errors name the proxy's address. `mask_ip.sed` replaces the
address with `<hidden>` on those lines (and on any lines in between the IP lines and the image's
"Keep in mind IP may not be stable" line) before the output reaches the step log (public) or
`scrape-output.log`; every other line passes through unchanged. On a GitHub runner, scrape.sh
also tells GitHub to hide the proxy URL, its host and its password (`::add-mask::`); run by
hand it prints nothing about the proxy. Offline test: `bash test_mask_ip.sh`.

## When something else pushed during the run

The auto-save (every 30 minutes) and the final commit merge origin's branch with
`merge_keep_scrape.sh`, never with a bare `git pull` and `git add`:

- A conflict inside `_data/<state>` resolves to this run's files. A conflict anywhere else
  aborts the merge, and the step fails rather than guess.
- When scrape.sh replaced `_data/<state>` with the whole scrape (it sets
  `SCRAPE_REPLACED_DATA`), the final commit (`exact`) also keeps exactly this run's files after
  a clean merge, so a bill another push saved under another UUID doesn't stay as a second copy.
  When it didn't replace the folder (a held scrape it merged, a quiet session, a failure), a clean merge keeps what was
  pushed meanwhile.
- A conflict on `.windycivi/shrink_guard.json` (the shrink guard's state, below) resolves to
  origin's side.
- Nothing holding a conflict marker is committed. OH's 446 marker files (2026-07-21) came from
  the old `git checkout --ours ... || true`, which resolves nothing when both sides renamed a file.

Offline test (real git repos): `bash test_merge_keep_scrape.sh`.

## The shrink guard, and one file per bill

A scrape that exits 0 can still be cut short (IL: ~4k bills after ~19k; FL: a fraction of a full
scrape). So scrape.sh compares the fresh scrape's distinct bills with a fixed **base**: the
session's highest complete count, less the bills confirmed gone. **A scrape may lose up to 25
bills, 2% of a big session or 10% of a small one, and at least 1, before we hold it.** Exactly:
the allowed drop is max(1, floor(2% of base), min(25, floor(10% of base))), so a base of 9 allows
1, 36 allows 3, 250 or more allows 25, and 1,250 or more allows 2%. The four numbers are at the
top of scrape.sh's guard (`GUARD_MIN_DROP`, `GUARD_PCT`, `GUARD_CAP`, `GUARD_SMALL_PCT`).

The base only goes up on its own, on a scrape with no drop (or a gain); a scrape that drops
within the limit is accepted, but the base stays, so small drops night after night add up and are
held once their total passes the limit. It comes down only two ways: when an accepted scrape
removes K bills as gone (below), the base comes down by K in that same run; and by a reset by hand
(below). The run log shows the numbers, e.g. `🧮 Shrink guard: this scrape has 1031 bills; the
base (the last complete scrape that lost nothing) has 1029 (from …). A scrape may lose up to 25
bills, 2% of a big session or 10% of a small one, and at least 1: 25 here, so the limit is 1004:
accepted. …`

The base lives in the scraper repo, in `.windycivi/shrink_guard.json` next to `_data/`, committed
with every scrape: `{"base": {"bills": 1031, "at": "<UTC time>", "run_id": "<run>"}, "session":
"<session>", "held_nights": 0, "missing": {"<session>": {"<identifier>": <n>}}}`. A kept base keeps
its `at` and `run_id`. Where it has no base yet (a repo's first night with it), the nightly
release's tarball stands in (only an accepted scrape makes one; action.yml downloads it), and is
recorded with `"at": "from the nightly tarball"`. Failing both, `_data/<state>` itself: its
bills, less the files this run's own auto-saves copied in. That count isn't recorded as a base,
and holds more often (a bill gone from the site still counts). When the merge of two pushes
conflicts on this file (a rerun while another run pushed), `merge_keep_scrape.sh` keeps origin's.
Until 2027-01 the guard compared with `_data/<state>`: the last complete scrape plus every
auto-save since, so a renumbered or withdrawn bill held every later night (NV, IA and PA from
mid-December 2026).

A manual run that types a session other than the repo's own (the one in the state file, or,
before there is one, the one every bill in `_data/<state>` has) skips the guard: its files are
copied into `_data/<state>`, nothing is removed, the base, `held_nights` and the missing counts
don't move, and the commit says `Scrape-Complete: no`.

### Failed pages

scrape.sh reads the scrape's log with `failed_pages.awk`, which sorts every line that looks like a
failed page into **named** (the line names the bill: "Bill HB 504 did not scrape due to …",
"Skipping SB 836 https://…", "SKIPPED BILL: HB 30 -- …") and **unnamed** (any other ERROR or
CRITICAL line, a WARNING that says error, fail, skip, unable, could not or timed out, a traceback,
an exception, a failed attempt). Retries (scrapelib's "… sleeping for 10 seconds before retry",
PA's "There was an error in scraping … Retry 2:") aren't failures. When a line is unclear it
counts as unnamed. The file lists its patterns; `test_shrink_guard.sh` tests each one. The run log
and the step summary list every bill missing from the scrape but kept, with its count and why.

### One file per bill

Every scrape that exits 0 with files goes through `merge_scrape.sh`, so `_data/<state>` holds one
file per bill:

- A bill in the scrape: the fresh file; every older copy (any UUID) is removed.
- A bill not in the scrape keeps only its newest older copy, under its original (dated) file name.
  - **Held:** that's all; the missing counts don't move. A held scrape never removes the only
    copy of a bill.
  - **Accepted:** a night counts toward a bill's removal only when every failed page that night
    was named in the log and none of them was that bill. Then its count in `missing` goes up by
    one, and once it is missing from 3 such scrapes in a row it is removed, with its votes. If its
    own page failed (named), it keeps its copy and its count goes back to 0. A night with any
    unnamed failure doesn't count for anyone: the counts neither go up nor back to 0. A bill that
    comes back starts again from 0.
- Votes follow their bill: the fresh votes of a bill where the scrape has any (on a held night
  also the newest older scrape's, since a cut-short votes scrape may stop halfway through a
  bill's votes), else the votes of the newest older scrape that had votes for it, and none once
  the bill is gone. A scrape is told by the UUID's clock sequence and node (one pair per scraper
  process when Python's uuid1 uses libuuid, as on every image we run: NV, IA, PA, NH, MT, RI,
  usa checked); when the fresh scrape has more than 5 pairs they aren't trusted and no older vote
  of such a bill is removed. The votes of a bill that can't be read stay.
- Other files (jurisdiction, organizations, events): on an accepted night the fresh ones of a kind
  replace the older ones of that kind; on a held night the older ones stay too.
- Never removed: a file that isn't JSON, a bill with no identifier, and a bill or vote file whose
  name isn't a version-1 UUID.
- Before it removes anything, `merge_scrape.sh` proves it in git: every path it would remove is in
  the tree of the checkout's HEAD with its object present (`git ls-tree`, then `git cat-file
  --batch-check`: 0 missing), and no bill would be left without a file except the gone ones. If
  either fails it copies and removes nothing, and the night is treated like a failed merge
  (below). When it removed anything, the commit body says so, before the trailer: `Removed <n>
  superseded auto-save copies, plus <m> files of ids missing from 3 complete scrapes in a row with
  every failed page named; all stay in git history.`

What each kind of night does:

- **Accepted:** the merge above; a tarball of the scrape's own files goes to the nightly release and
  the date-stamped archive; the base moves up if nothing was lost, and down by K if K bills were
  removed as gone. Commit: `🕷️ Scrape data for <state> - <time>`, `Scrape-Complete: yes`.
  CA (`scrape-ca.sh`, its own path) replaces `_data/ca` with the whole scrape and says `yes` too.
- **Held** (failure type `P1_SHRINKING_OUTPUT`): the merge above; no tarball, the nightly release
  and the base untouched; `held_nights` goes up by one. Commit: `🧩 Merged scrape data for <state>
  after shrink`, `Scrape-Complete: no`. The run stays green for 2 held nights in a row; from the
  3rd it ends red, after the merge and the commit, with `Shrink guard holding: <state>: N nights
  held, fresh <n> vs base <b>; if the drop is real, reset the base (see README)`. An accepted night
  sets `held_nights` back to 0. A held night with no base tarball or release to fall back on
  still merges and commits.
- **Accepted, but `merge_scrape.sh` failed** (a full disk, a failed proof): never a wipe. The
  fresh files are copied into `_data/<state>` and nothing is removed; if even the copy fails, the
  folder is left as it is. The base, the missing counts and `held_nights` don't move; no tarball;
  a `::warning::` says so. Commit: `🕷️ Scrape data for <state> - <time>`, `Scrape-Complete: no`.
- The 30-minute auto-save (`🔄 Auto-save in-progress scrape for <state> - <time>`) and any other
  final commit (a failed or empty scrape) say `Scrape-Complete: no`; `merge_keep_scrape.sh`'s merge
  commit (`🔄 Auto-merge: kept scraped data`) says what the commit it merges says. The trailer is
  the commit message's last paragraph. Read it from the newest commit that touched the folder, so
  a later commit of something else (a workflow update) doesn't hide it: `git log -1
  --format='%(trailers:key=Scrape-Complete,valueonly)' -- _data/<state>`. After an exact merge
  that is the scrape commit itself.

### Resetting the base

When a drop is real (bills withdrawn, a session split, a site that lists fewer bills for good),
every night is held until the base is reset. Check the held scrape's numbers in the run log first.
Then, in the scraper repo's checkout, with `<bills>` the fresh count from the red run's message:

    mkdir -p .windycivi && jq -n --argjson n <bills> '{base: {bills: $n, at: (now | todate), run_id: "reset by hand"}, held_nights: 0, missing: {}}' > .windycivi/shrink_guard.json

and commit and push `.windycivi/shrink_guard.json`. The next scrape is compared with that count.
The missing counts start again from 0, which only delays a removal.

Removed copies aren't lost: every committed file stays in the scraper repo's git history (nothing
here rewrites it), and every accepted scrape's own files are in its tarball on the date-stamped
`archive-<state>-<date>` release (the `nightly` release holds only the latest). Offline test:
`bash test_shrink_guard.sh`.
