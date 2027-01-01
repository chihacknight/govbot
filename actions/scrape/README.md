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
  When it saved nothing (a shrink, a quiet session, a failure), a clean merge keeps what was
  pushed meanwhile.
- Nothing holding a conflict marker is committed. OH's 446 marker files (2026-07-21) came from
  the old `git checkout --ours ... || true`, which resolves nothing when both sides renamed a file.

Offline test (real git repos): `bash test_merge_keep_scrape.sh`.
