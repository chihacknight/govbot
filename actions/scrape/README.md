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
"Unverified HTTPS request" warnings name the proxy's address. `mask_ip.sed` replaces the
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
- Nothing holding a conflict marker is committed. OH's 446 marker files (2026-07-21) came from
  the old `git checkout --ours ... || true`, which resolves nothing when both sides renamed a file.

Offline test (real git repos): `bash test_merge_keep_scrape.sh`.

## The shrink guard, and one file per bill

A scrape that exits 0 can still be cut short (IL: ~4k bills after ~19k; FL: a fraction of a full
scrape). So scrape.sh compares the fresh scrape's distinct bills with a fixed **base**, the last
complete scrape that lost nothing: **a scrape may be up to 25 bills or 2% (whichever is more)
below the last scrape that lost nothing, before we hold it.** The base moves up only on a scrape
with no drop (or a gain); a scrape that drops within the tolerance is accepted, but the base stays,
so small drops night after night add up and are held once their total passes the tolerance. The
run log shows the numbers, e.g. `🧮 Shrink guard: this scrape has 1031 bills; the base (the last
complete scrape that lost nothing) has 1029 (from …). A scrape may be up to 25 bills or 2%
(whichever is more) below it: 25 here, so the limit is 1004: accepted. It lost nothing, so the base
is now 1031.`

The base lives in the scraper repo, in `.windycivi/shrink_guard.json` next to `_data/`, committed
with every scrape: `{"base": {"bills": 1031, "at": "<UTC time>", "run_id": "<run>"}, "missing":
{"<session>": {"<identifier>": <n>}}}`. Where it has no base yet (a repo's first night with it),
the nightly release's tarball stands in (only an accepted scrape makes one; action.yml downloads
it); failing both, `_data/<state>` itself, which isn't recorded as a base and holds more often.
Until 2027-01 the guard compared with `_data/<state>`: the last complete scrape plus every
auto-save since, so a renumbered or withdrawn bill held every later night (NV, IA and PA from
mid-December 2026).

Every scrape that exits 0 with files goes through `merge_scrape.sh`, so `_data/<state>` holds one
file per bill:

- A bill in the scrape: the fresh file; every older copy (any UUID) is removed.
- A bill not in the scrape keeps only its newest older copy, under its original (dated) file name.
  - **Held:** that's all. A held scrape never removes the only copy of a bill.
  - **Accepted:** if the log names its page as failed this run ("Bill HB 504 did not scrape due to
    the page scraping error", "Skipping SB 836 https://…, No title found"), it keeps its copy and
    its count doesn't move. Otherwise its count in `missing` goes up by one, and once it is missing
    from 3 complete scrapes in a row it is removed, with its votes. A bill that comes back starts
    again from 0. A scraper that fails a page without naming the bill in its log can't be told
    apart from a bill gone from the site: such a bill counts as missing, so "missing from 3
    complete scrapes in a row" may include pages that failed to load.
- Votes follow their bill: the fresh votes of a bill where the scrape has any, else the votes of
  the newest older scrape that had votes for it (a scrape is told by the UUID's clock sequence and
  node), and none once the bill is gone.
- Other files (jurisdiction, organizations): the fresh ones.

What each kind of night does:

- **Accepted:** the merge above; a tarball of the scrape's own files goes to the nightly release and
  the date-stamped archive; the base moves up if nothing was lost. Commit: `🕷️ Scrape data for
  <state> - <time>`, `Scrape-Complete: yes`.
- **Held** (failure type `P1_SHRINKING_OUTPUT`; the run stays green): the merge above; no tarball,
  the nightly release and the base untouched. Commit: `🧩 Merged scrape data for <state> after
  shrink`, `Scrape-Complete: no`.
- The 30-minute auto-save (`🔄 Auto-save in-progress scrape for <state> - <time>`) and any other
  final commit (a failed or empty scrape) say `Scrape-Complete: no`; `merge_keep_scrape.sh`'s merge
  commit (`🔄 Auto-merge: kept scraped data`) says what the commit it merges says. Format reads the
  trailer: `git log -1 --format='%(trailers:key=Scrape-Complete,valueonly)'`.

Removed copies aren't lost: every committed file stays in the scraper repo's git history (nothing
here rewrites it), and every accepted scrape's own files are in its tarball on the date-stamped
`archive-<state>-<date>` release (the `nightly` release holds only the latest). Offline test:
`bash test_shrink_guard.sh`.
