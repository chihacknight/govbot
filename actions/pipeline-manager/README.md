# Pipeline Manager

Every jurisdiction's scraper and data repos, from one config file.

## jurisdictions.yml

**The single source of truth** for every jurisdiction (schema: `jurisdictions.schema.json`).
Per state:

- **settings:** `name`, `scrape_cron` (its daily time, UTC), `labels` (`working` = in
  `govbot clone all`), and where they differ from `defaults`: `runner` (`github` /
  `proxy` = GitHub-hosted through tinyproxy / `self-hosted`), `scrapers` (e.g. `bills votes`),
  `scrape_timeout_minutes`, `docker_image`, `toolkit_branch`; `repo_secrets` lists the repo-level
  secrets a new pair's scraper repo needs set by hand.
- **`sessions:`** one entry per legislative session, each a pair of repos:
  `govbot-openstates-scrapers/<st>-<id>-scraper` + `govbot-data/<st>-<id>` (the id lower-cased;
  characters outside `[a-z0-9._-]` become `-`). `schedule` defaults to the state's `scrape_cron`;
  `manual` = no schedule. Anything else on a session overrides the state's settings.
- **`old_repos:`** the one-repo-per-state pair from before the 2026-11 reorg: `history` (moved to
  `govbot-history`, read-only) or `manual` (still running in the live orgs, managed by hand: dc gu
  mi mp nj oh pa usa vi).

Readers: the govbot CLI (`just generate` builds its state and repo list from this file), the site
build (`scripts/data_repos.py`, `scripts/build_catalog.py`), the fleet monitor, the audits and the P2P
work list (`work_list.py`).

## jurisdictions.py

```bash
python3 jurisdictions.py plan --session tx-90r    # dry run: names, workflows, secrets; reads GitHub only
python3 jurisdictions.py render                   # render every pair (offline)
python3 jurisdictions.py apply --session tx-90r   # create or update that pair
```

It renders `templates/openstates-scrape` (`openstates-scrape-paused` for a `manual` schedule) for
the scraper repo and `templates/openstates-to-ocd-files` for the data repo, with `render.py`.

- It never deletes a repo (there is no delete code).
- It never writes to `old_repos` (history or manual).
- It creates repos public, and only after `moved.py`'s `refuse_to_create` confirms a 404: a name
  that redirects to a moved repo is never taken.
- It updates a repo only when GitHub answers with exactly that name. An update replaces `.github/`
  with the rendered files; data is untouched.
- `apply` needs explicit `--session`s; nothing runs it automatically.

Workflow names include the session ("OpenStates Scrape for tx 90R").

## Finishing a session

Give the session `schedule: manual` (or remove its schedule) and re-run `jurisdictions.py apply`
for it. Once its last scrape and its text extraction have finished, the pair moves to
`govbot-archive`, by hand:

1. Remove `.github/workflows/` from the data repo and the scraper repo (one commit each), so
   nothing runs there. Taking a session out of `jurisdictions.yml` doesn't stop anything:
   `apply` only acts on the sessions listed, and never disables or deletes a repo.
2. Transfer both repos to `govbot-archive` (GitHub redirects the old addresses).
3. Run `python3 archive_repos.py` (it reads the org), take the session out of
   `jurisdictions.yml`, then rebuild what reads them: `python3 ../../scripts/build_catalog.py`,
   `just generate` in `actions/govbot`, and `./render-snapshots.sh`. One PR.

`archive-repos.json` lists every repo in `govbot-archive`, one finished session each. The catalog,
`llms.txt`, the site and `govbot clone` read such a session from its archive repo only (`:archive`
part), never from the older copy in `govbot-history`, and leave out a pair in
`jurisdictions.yml` with the same session (a catch-up scrape whose result goes into the archive
repo as a correction).

## volunteers.yml and work_list.py (P2P scraping)

Volunteers can run a session pair's scrape on their own machine with `govbot contribute run`
(design: the "P2P:" PRs). `volunteers.yml` (schema: `volunteers.schema.json`) holds the
OpenStates image pinned by digest, the job limits (`job_defaults`, per-pair overrides in `jobs`;
`rpm` is the request rate, volunteers never use `--fastmode`), `source_hosts` per state (the
legislature's own hosts, the only ones land spot-checks bill pages on; needed for every state with
a volunteer), and the invite-only volunteers: a name, the public key from `govbot contribute
init`, and the pairs delegated to them. Paste the key exactly as `govbot contribute init` prints it:
govbot matches delegates by that exact string, so a re-encoded key silently gets no jobs.

The builder holds every job to govbot's own rules (`check_job`, the same checks as
`Job::validate` in `actions/govbot/src/contribute.rs`): only `openstates/scrapers` pinned by
digest, a known platform, limits in range, source hosts. If any job would be refused, the build
fails and nothing is written, because govbot refuses a whole work list over one bad job.

```bash
python3 work_list.py build -o work.json     # one job per pair that has a volunteer
govbot sign sign --key publisher.key --type work work.json > work.signed.json
```

The output's shape is `schemas/govbot.p2p.work.schema.json`. The sequence is the issue time in
Unix seconds, so each build is higher than the last. A pair on a custom `docker_image`, or CA
(it needs MySQL), is refused rather than offered to volunteers.

## Tests

```bash
python3 test_jurisdictions.py   # the file against its schema, the tool and work_list.py (offline)
python3 test_moved.py           # the redirect guard (offline)
./render-snapshots.sh           # every pair into __snapshots__/jurisdictions/, work lists into __snapshots__/work/
```

## Other scripts

- `legiscan-audit.py`: cross-checks our bill counts against LegiScan (reads `jurisdictions.yml`).
- `scripts/`: older one-off maintenance scripts, mostly for the retired `windy-civi-pipelines`
  org; not part of the current pipeline.
