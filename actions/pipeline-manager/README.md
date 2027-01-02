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
  A new session is listed only once its session has bills (at the source or in OpenStates), and
  applied soon after its PR merges: a listed pair that scrapes 0 bills is an auditor problem
  (EMPTY_SCRAPE), and `govbot clone <st>:current` needs an applied pair.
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
- A new data repo's first commit has `.windycivi/layout` = `two_branch` (originals in
  `refs/govbot/files`, never on main), also when that first push failed and the next `apply` updates the
  empty repo. A repo with commits never gets the marker from `apply`; `plan` warns about a data repo without it.
- `apply` needs explicit `--session`s; nothing runs it automatically.
- When `apply` has just created a pair's scraper repo and pushed its workflow, it starts that repo's
  first scrape. This is one `workflow_dispatch` of `openstates-scrape.yml` on main with the default
  inputs, so the session comes from the workflow.
  - It runs after the data repo (and its seed) is done.
  - It's tried up to 5 times, 3 s apart, because a new workflow can take a moment to register.
  - It prints `started first scrape on <repo>` and the workflow's page.
  - It never runs on an update, never for a `schedule: manual` pair, and never when the data repo
    wasn't made.
  - It never runs for a pair with `repo_secrets` (DC, IL, IN, NY): those secrets are set by hand first.
    `apply` says which secrets go on which repo, then gives the `gh workflow run` line to use after, and
    `plan` says "no first scrape until <secrets> are set by hand".
  - When this run made only the data repo (an earlier apply made the scraper repo and stopped), it
    dispatches nothing and prints the `gh workflow run` line for a hand start. For a pair with
    `repo_secrets`, it says to set them by hand first.
  - If the dispatch fails, it warns with the `gh workflow run` line to start it by hand, and the apply
    still finishes.
  - `plan` shows `would start first scrape` for a new pair.
  - Why: a first night left to the cron broke in three places (extract and its restart job red on the
    empty data repo, format reading a scrape still in progress). Hand-started first runs had none of
    these (2027-01-02).
- An update also replaces each repo's `README.md` with the rendered one, so a section written there by
  hand is lost. A patched session's notice comes from its `patch:` entry (below); sources and gaps go
  in the data repo's `PROVENANCE.md`, which `apply` never writes.

Workflow names include the session ("OpenStates Scrape for tx 90R").

## Patched and local scrapers

Every session on `runner: self-hosted` (the home runner) says why, in one of two ways:

- **`local_reason:`** it stays there for good, e.g. the site blocks or throttles GitHub's runners, or
  a run outlasts GitHub's 6-hour job limit. Set on the state or the session.
- **`patch:`** it runs our fix of an OpenStates scraper until upstream releases it, then goes back to
  `openstates/scrapers:latest` (and GitHub's runner where it can). Session only:

```yaml
patch:
  stage: running-patched        # test | running-patched | upstream | watching | back
  fixes: NJ statute citations (Codification column)
  fork_branch: tamara-builds/openstates-scrapers:fix/nj-codification-citations
  fix_commit: '1a2b3c4d5'       # the fork commit in the image (the branch can move on)
  base_upstream: 'ca6b4f69b'    # the upstream commit it was built on
  our_issue: openstates/issues#1234                 # from stage upstream on
  our_pr: openstates/openstates-scrapers#5678       # from stage watching on
  since: '2027-01-02'           # date it entered this stage (quoted)
  checked: '2027-01-04'         # judged checked, by hand (below); the three go together
  checked_commit: '1a2b3c4d5'   # the fix_commit it was checked on
  checked_notes: claude-chats/patched-scrapers/nj-checked.md   # the written expectation and the runs
```

**Checked** (Tamara, 2027-01-01; it replaced 3 clean days): a fix is ready for our own issue, then the upstream
PR, once it ran in the live pipeline (scheduled or started by hand) and the case it fixes occurred in a run, the output was checked against a
written expectation (what should change, what shouldn't), and a second run changed nothing new. That's
judged by hand and recorded with the three `checked` fields. It follows the fix's code, not the image: after a re-pin
or rebase that leaves the fix's code as it was, move `checked_commit` to the new `fix_commit`; after a change to the
fix, check it again. `checked` covers every fix in `fix_commit`: when the commit carries more than one, record it only
once all of them are checked (one that goes upstream sooner goes as its own issue and PR, tracked by hand in its
notes). The state auditor shows ready for upstream only while `checked_commit` is `fix_commit`.

| Stage | Image (`docker_image`) | Published | README notice |
|---|---|---|---|
| test | the default | no: a full run on the home runner by hand, compared with the current data | no |
| running-patched | ours, pinned `ghcr.io/govbot-openstates-scrapers/openstates-scrapers@sha256:…` | on the session's schedule | yes |
| upstream | ours | on the session's schedule | yes |
| watching | ours, until the PR is merged **and** in `openstates/scrapers:latest` | on the session's schedule | yes |
| back | the default again; one compared run, then the entry is deleted | on the session's schedule | no |

`jurisdictions.py` refuses an entry whose image doesn't match its stage, a stage without the
issue or PR it needs, an empty or unquoted value (quote dates and commits), a ghcr.io image without
an entry, and a self-hosted session with neither field. A state's `local_reason` isn't passed to a
session that sets its own runner off the home runner, or has a `patch:`. While our image is published, the
data repo's README gets a "Where this data comes from" section built from the entry; write the
repo's `PROVENANCE.md` (sources, dates, known gaps) when the stage moves to running-patched
(`plan` and `apply` warn while it's missing). Each
repo that pulls our image needs the Read role in the package's "Manage Actions access" (see
`actions/scrape/action.yml`, "Log in to ghcr.io").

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
