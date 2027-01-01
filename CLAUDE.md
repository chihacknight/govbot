# CLAUDE.md

This file provides senior engineering-level guidance for Claude Code when working on this codebase.

## Project Overview

This is **govbot** - a monorepo for distributed data analysis of government updates. Git repos function as datasets, including legislation from 56 jurisdictions (50 states, federal, DC and 4 territories). The `actions/` folder contains self-contained modules that can run as shell scripts or GitHub Actions.

**AI-readable catalog access**: `llms.txt` (repo root) is a plain-language guide that
teaches any AI assistant to read the govbot data repos (`govbot-data` per-session repos, `govbot-history`
for sessions up to 2026, `govbot-archive` for finished sessions, one repo each; `catalog.json` is generated from
`jurisdictions.yml` and `actions/pipeline-manager/archive-repos.json` by `scripts/build_catalog.py`) directly
over HTTPS — no CLI, phone-friendly — and `catalog.json` (repo root) is the
machine-readable directory of every jurisdiction repo plus the bill path pattern. Keep
both in sync with the real data layout (they are also published at `getgovbot.org/llms.txt` and `/catalog.json`, copied into the build with `sitemap.xml` by `scripts/build_sitemap.py`, which the deploy workflow runs after `mdbook build` and which also finishes each page's `<head>` — a canonical address, social-share tags from the page's own title and description (and, on every page, one shared preview image: `docs/src/og.png`, 1200x630, drawn by `scripts/build_og_image.py` from Erin Grumieaux's hand-drawn Govbot — rebuild it there and commit the PNG; `build_sitemap.py` replaces any other image or card tag; the robot art itself is `docs/src/dashboard/assets/govbot/`, cut out of the source scan by `scripts/build_govbot_art.py`, and no other Govbot mascot is used on the site), the landing's real title, and FAQ markup generated from the landing's visible questions (so add or edit a question in `docs/src/readme.md` and the markup follows; `test_build_sitemap.py` guards it). The landing's site/organization/dataset JSON-LD is the static `<script>` at the end of `readme.md`; `docs/src/robots.txt` states the crawler policy) (the authoritative per-repo pattern lives in each
repo's own `data.json`); the README's "Read it from an AI assistant" section links them. CI (`deploy-docs.yml`, on PRs and pushes only, never on the scheduled refresh) fails if `catalog.json` or `catalogs/data.json` is stale (`python3 scripts/build_catalog.py --check`; the second is the Desktop dashboards' data catalog registry, a Project Open Data v1.1 catalog generated from the first plus `other_datasets()`, see `apps/desktop/DASHBOARDS.md` section 2), checks that registry with `python3 scripts/check_catalogs.py` (the vendored POD schema in `schemas/pod-v1.1/` plus the `x-govbot` rules) and runs `pytest scripts`; the script dependencies are in `scripts/requirements.txt`.

## Senior Engineering Prompts

Use these meta-prompts to guide architectural decisions and code quality.

### Ask on every change (before you call it done)

Run every change — feature, fix or redesign — through these five questions, and say what you
found when you report back:

1. **Is it built in the most secure way?** No secrets in the repo or the browser; user/feed text
   escaped before it hits the DOM (`textContent`, never raw `innerHTML` with outside data); external
   links `rel="noopener"`; only documented public APIs (never scraped search pages); scripts and
   workflows get the least access they need.
2. **Is it built in the most efficient way?** A page downloads only what it shows (see "No page
   downloads every bill"); work happens once at build time, not on every visit; animations stop when
   unseen and animate only `transform`/`opacity`; nothing large loads before it's needed.
3. **What regressions could it introduce?** Check the other pages and links that touch the same
   data or helper (deep links, RSS, search, the shared shell), both themes, phone + desktop,
   reduced motion, and accessibility: keyboard alone, names a screen reader can read, 4.5:1 text
   contrast (`ACCESSIBILITY.md`). Prove it: run the offline tests and click through in a browser.
4. **Is there dead code, duplicate logic or an unused component?** Delete leftovers from retired
   features (functions, CSS, markup, comments) instead of hiding them; keep one copy of shared
   helpers (`docs/src/dashboard/assets/govbot-utils.js`, the shell templates) instead of page copies.
5. **Is anything more complicated than it needs to be?** Prefer the smallest, plainest change that
   works; remove options, flags and branches nothing uses.

### Architecture & Design

- **"What are the second-order effects of this change?"** - Before implementing, consider how changes propagate through the system. Changes to schemas affect downstream consumers. Changes to data formats affect all pipelines.

- **"Does this belong here, or does it belong closer to the data?"** - Prefer transformations at the source. If scraping logic can filter data early, don't defer filtering to format/extract stages.

- **"What's the failure mode?"** - For every external dependency (APIs, file systems, network), define what happens when it fails. Government data sources are notoriously unreliable.

- **"Can this run without network access?"** - Prioritize offline-first design. Snapshots exist for a reason - they enable testing and development without live data.

### Code Quality

- **"Would this work in a fresh clone?"** - No implicit state. All dependencies must be explicitly declared. All paths must be relative or configurable.

- **"Can I understand this in 6 months?"** - Prefer explicit over clever. Government data has edge cases - document them inline, not in external docs that drift.

- **"What's the smallest change that solves this?"** - Resist scope creep. A bug fix is not a refactor opportunity. A new feature doesn't require rewriting adjacent code.

- **"Is this tested by snapshots?"** - If a change affects output, update or add snapshots. Snapshots are the source of truth for expected behavior.

### Data Pipeline Principles

- **"Schema-first thinking"** - Define the shape of data before writing transformation code. Use `/schemas` folder. JSON Schema enables cross-language validation.

- **"Idempotency is non-negotiable"** - Running a pipeline twice should produce the same result. No side effects that accumulate.

- **"Trace data lineage"** - Every output should be traceable to its source. Include metadata about when and how data was fetched.

- **"Fail loudly, recover gracefully"** - Validation errors should halt pipelines. Missing optional data should not.

### Performance & Scale

- **"What happens with 10x the data?"** - Current scale is ~47 jurisdictions. Consider: What if we add counties? Cities? Federal agencies?

- **"Can this be parallelized?"** - State-level operations are inherently parallel. Pipelines should support concurrent execution.

- **"Memory vs. streaming"** - Large datasets should be processed as streams, not loaded entirely into memory.

### Contribution Guidelines

- **"Does this have an `action.yml`?"** - New actions must be GitHub Actions-compatible.

- **"Where are the snapshots?"** - Each action manages snapshots via `render-snapshots.sh`. Add test data in `__snapshots__/`.

- **"CLI-first, API-second"** - Prefer shell-composable tools. Unix pipe friendliness enables automation.

## Monorepo Structure

```
apps/
  desktop/      # Govbot Desktop: Tauri app that installs the CLI + MCP server and connects them to Claude
actions/
  extract/      # Data extraction utilities
  fleet-monitor/     # Observability for the scraper and data-repo fleets
  format/       # Data transformation and formatting
  govbot/       # CLI tool for interacting with government data
  pipeline-manager/  # Orchestrates data pipelines
  report-publisher/  # Generates reports
  state-auditor/  # Daily log and "needs you" items for the running OpenStates scrapers
  scrape/       # Web scraping for government data sources
  openstates-scrape-audits/  # Weekly/daily checks that catch OpenStates scraper failures a green checkmark hides
schemas/        # Shared JSON schemas for data validation
scripts/        # Repository-level utility scripts
```

## Govbot Desktop (`apps/desktop/`)

A Tauri 2 app (Rust backend in `src-tauri/src/lib.rs`, Svelte/TS UI reusing
`docs/src/dashboard/assets/govbot.css`) that is the easy way to connect govbot to Claude Code and
Claude Desktop. It ships two programs as Tauri sidecars, built by `apps/desktop/scripts/build-sidecars.sh`:
the `govbot` CLI and `govbot-mcp` (`actions/mcp` compiled by `bun build --compile`, so no Node is
needed). Every launch copies both to `~/.govbot/bin/` and makes the data folder. At launch and after every download it runs `govbot index bills` in the background at low priority (`src-tauri/src/index_job.rs`), so Claude's `search_bill_text` can read the bill text; Stop under the Data heading pauses it until Resume (`index_paused` in desktop-settings.json), quitting or changing folder kills it (safe; the next run resumes), and the Data line and each tile's "Searchable by Claude" come from `govbot index status` (`src/searchIndex.ts`, tested in `tests/searchIndex.test.mjs`). The app is built around that one folder: a bar under the header shows it (Change… opens the native picker, Show in Finder / File Explorer / folder; the path shows `~` on Mac and Linux and in full on Windows), it's saved in `~/.govbot/desktop-settings.json` (`src-tauri/src/folder.rs`; invalid or missing settings fall back to `~/govbot-workspace`, nothing is moved on change), Data shows what's in it, and Connect gives it to Claude as `GOVBOT_WORKSPACE`; a client connected to another folder shows `other_folder` with a "Use this folder" action. Connect runs
`claude mcp add govbot --scope user …` (the name must come before `-e`, which is variadic) or edits
Claude Desktop's config (dated backup first; other entries kept; invalid JSON never overwritten).
The header switches between **Home | Explore | Settings** (a "N running" jobs menu sits beside it). Home (`src/home/`, see the Desktop README's "Home") is "Audit your Politicians": a scorecard per politician (`Scorecard.svelte`; involvement only, never a stance) with a "(sources)" drawer (`Sources.svelte`) that lists every item counted and links the official record and the govbot data file, a journey panel for the setup jobs (`JourneyPanel.svelte`, `journey.ts`, `jobs.svelte.ts`; the audit, the chamber rankings and a finished `my_tag` are kept in `~/.govbot/cache/audit/` per stamp of everything they read, `src-tauri/src/audit_cache.rs`, so a refresh with nothing changed never counts again), Money (FEC donors, one fetch at a time), federal executive orders and Chicago City Council (aldermanic scorecards from the council's own records; its tags live under `state:il/place:chicago`). Settings holds what Home used to be: Connect Claude, Data and the folder, and at the top **You**, the two core settings (where you live as districts, never an address; the issues), the single source For You, the Explorer and the dashboards' `settings` read (`src/settings/you.svelte.ts`); a fresh install opens Settings as a four-step wizard (`src/settings/Wizard.svelte`). The app never runs `govbot tag --overwrite` (the tag cache re-scores only what changed). The old My Politicians tab (`src/politicians/`) now feeds Home's setup. The **Explorer** (`src/explorer/`; its logic in `explorer.ts`/`billPanel.ts`, tested by `npm test` with `node --test`) browses downloaded bills: the `explorer_catalog` command runs `govbot query catalog` for the picked jurisdiction (the window filters, searches and sorts the rows itself: a bill-number query matches bill numbers only, exact first; words must all appear), "All downloaded" in the picker mounts `SearchAll` (`search.ts`, every catalog in one `explorer_catalog` call, the same query rules), Export CSV goes through `csv_export::export_csv`, which opens the save dialog itself and writes only to the path it returns (the window never names a path, so there is no `dialog:allow-save`), the **Recent** strip above the search (`RecentStrip.svelte`, logic in `recent.ts`; classifies a bill by its newest action's `latest_action_class`, else wording, via `becameLaw`/`passedChamber` in `billPanel.ts`; catalogs shared with `SearchAll` through `catalogStore.ts`, a failed batch retries each state alone) lists what became law, passed a chamber or is new lately; the first tab, Map, mounts `MapView` (`map.ts`: the old site map's heat steps and #353 fills on a fixed dark background; outlines `src/explorer/us-states.json`, rebuilt by `apps/desktop/scripts/make-us-states.mjs` from us-atlas 3.0.1 (Census boundaries, d3 Albers USA; run command in the script header); counts from `overview::explorer_overview`, which runs the same `query catalog` through `read_catalog` and returns only `{states, failed}`: a failed batch retries each state alone, like `catalogStore`, and an unreadable state is drawn as downloaded and named, never offered for download. The map has no Recent list of its own; the Explorer's one Recent is RecentStrip on Bills. Congress, the territories and DC (too small to click) are buttons under the map that say what they do ("Explore →" / "Download ↓"), and the legend gives the fewest bills for each shade; the List tab (`view="list"`) is the same as a table. The tabs are Map · List · Bills · Topics · People; Topics (`TopicsView.svelte`, `topics.ts`) counts the downloaded bills by topic and sorts unsorted places with `my_tag` and My Politicians' built-in issues. On Windows the first launch with nothing downloaded fetches five places' current sessions (`src/starter.ts`: IL, WI, MI, MN, DC, with OH/IN/IA standing in; once ever, `govbot-starter-downloaded`). A state that isn't downloaded calls `goToData(j)`, which filters Home's Data list to it, an exact name first), the People tab mounts `PeopleView` (`people.ts`, `people.rs`: the roster file `govbot roster` saves under `<data>/roster/<code>.json`, read locally; a successful download runs `people::fetch_quietly`, which logs and never fails the download; Congress `usa` reads `us.json`; sponsor-name matching, "never guess", is in `apps/desktop/src/explorer/people.ts`), and a row opens `BillPanel` through `query_bill` (`govbot query bill`, plus the bill's folder for Show in folder). **Links to a bill** are `govbot://bill/<state>/<session>/<bill>` (a released contract; session optional; read strictly by `src/explorer/deepLink.ts`, which also decides which part to offer when the state isn't downloaded): `DeepLinkHost` opens `BillPanel` or asks before downloading through the page's own `data()`, the scheme is declared in `tauri.conf.json` (`plugins.deep-link`, capability `deep-link:default`), `tauri-plugin-single-instance` is registered first so a second launch hands its link to the running window (two copies of the app share one name, since it comes from the identifier), and `register_all` runs only for an AppImage or with `GOVBOT_REGISTER_LINKS` set. Explorer files live in `src/explorer/`, not `src/lib/`: the root `.gitignore` ignores every `lib/` folder. Native `<select>`s are drawn by the app (`appearance: none`), because WebKitGTK paints them with the GTK theme and they were unreadable in dark mode. Data reads `catalog.json` plus `govbot clone --list --json` (added for the app: each
locale's repos with `part`, cloned, size_bytes; `--no-sizes` skips measuring, size_bytes is null, because the walk takes 30 s+ on big repos and the app asks for sizes after the list) and gives every jurisdiction one Download for its
latest data, the **current session** (session pair or live repo), with the **archive**
(govbot-history and the state's govbot-archive repos) behind an "Other versions" link; each is downloaded separately via `govbot clone <code>:current` / `<code>:archive` (`git::split_part` / `part_of`; the
same suffix works for `delete`, which also removes each deleted folder's `<data>/index/<folder>`; Desktop stops the index job meanwhile). A plain `govbot clone <code>` takes both parts, except an old repo that only repeats sessions with their own repo (jurisdictions.yml `old_repos.sessions`, e.g. a state's one repo kept from before its 2026-12 move to a session pair): `locale_generated::ON_REQUEST_ONLY`, cloned only with `<code>:archive`. An archive download asks first, with its size from GitHub's repo API. The app opens in the light
theme; a header menu picks Light theme / Dark theme / Match system. The Connect cards are a state
machine (`apps/desktop/src-tauri/src/connect.rs`: not_installed, not_connected, connected,
connected_via_extension, needs_restart, failing, other_setup, error, plus warnings), rendered by an
exhaustive `view()` and logged to `~/.govbot/logs/desktop.log`; the table is in its README.
Styling is flat page colour +
lifted panes + glass for floating UI, all through `--app-*` tokens (themes override tokens). **Mac window:** no title bar
(`titleBarStyle: "Overlay"`, `hiddenTitle`, `trafficLightPosition` 20,37 in `tauri.conf.json`): the close/minimise/zoom buttons sit
on the header, which is the drag region on Mac only (`data-tauri-drag-region`, needs `core:window:allow-start-dragging`) and leaves
them 100px (`.top.mac`, dropped in full screen); Linux and Windows keep their normal title bar. **Windows** (Dec 2026): OS words come from `src/platform.ts` (File Explorer, "quit Claude Desktop from its icon next to the clock"); `folder.rs` keeps paths in plain `C:\...` form (`dunce`, never the `\\?\` form `canonicalize` gives); JSON configs saved with a byte-order mark are read (`without_bom`); the Microsoft Store (MSIX) Claude Desktop is found by its package folder (`claude_store_package`, `%LOCALAPPDATA%\Packages\Claude_*`) and its config read and written in `%LOCALAPPDATA%\Claude-Data\<package folder, lowercased>` (current builds, Dec 2026), else the package's `LocalCache\Roaming\Claude` (older builds; `store_desktop_dir`); downloads show a progress bar (`run_with_progress` reads stderr split at `\r` as well as `\n`, since git redraws "Receiving objects: n%" with `\r`, and passes on each new percentage; `src/progress.ts`); and `fit_to_screen` shrinks the window to the screen's usable area when the 1040x760 window doesn't fit (a 1080p laptop at 150%). Screenshots draw the buttons at that spot. Release: `.github/workflows/desktop-release.yml` (Apple Silicon `.dmg`, Windows x64 NSIS `-setup.exe`, Linux; updater key `windows-x86_64`;
signs only when the Apple secrets exist). `apps/**` is on deploy-docs' fast path. **Self-update:** Tauri's updater checks `latest.json` on the
latest GitHub release at launch and every 6 h, downloads signed updates in the background and offers
"Restart to update" (`src/updates.svelte.ts`; release steps and signing-key rules in the README's Updates
section). See `apps/desktop/README.md`.

## Key Conventions

1. **Snapshots as Tests**: `__snapshots__/` folders contain real outputs used for validation
2. **Schema Validation**: Use JSON Schema from `/schemas` for type definitions
3. **Multi-language**: Actions can be Python, Bash, Rust, or TypeScript
4. **Portable by Default**: Everything should run as basic scripts with args

## Common Commands

```bash
govbot init          # Create govbot.yml config
govbot clone all     # Download all state legislation datasets
govbot clone wy il   # Download specific states
govbot clone il:current   # Only the current session's repo (small, kept up to date)
govbot clone il:archive   # Only the govbot-history archive of earlier sessions (large)
govbot logs          # Stream legislative activity as JSON Lines
govbot logs | govbot tag  # Process and tag data
govbot load          # Load bill metadata into DuckDB
govbot build         # Generate RSS feeds
```

## DuckDB Integration

The `govbot load` command loads bill metadata into a DuckDB database for SQL analysis.

**Prerequisites**: DuckDB CLI must be installed (`brew install duckdb` or see https://duckdb.org/docs/installation/)

**How it works**:
- Shells out to `duckdb` binary (not a Rust library dependency)
- Reads all `metadata.json` files from cloned repos
- Creates `bills` table and `bills_summary` view
- Database saved to `./govbot_data/govbot.duckdb` (under the directory you run govbot from, or `$GOVBOT_DIR`)

**Usage**:
```bash
govbot clone all                    # First, get the data
govbot load                         # Load into DuckDB
govbot load --memory-limit 32GB     # For large datasets
duckdb --ui govbot_data/govbot.duckdb   # Open in browser UI
```

See `actions/govbot/DUCKDB.md` for query examples and schema documentation.

## Testing with Mock Data

Mock legislative data is available for offline development:
- Location: `actions/govbot/mocks/govbot_data/repos/`
- Contains: Wyoming (wy) and Guam (gu) sample data
- Usage: `govbot logs --govbot-dir ./actions/govbot/mocks/govbot_data`

## Bill activity logs (`action_logs.jsonl`, `vote_event_logs.jsonl`)

Each bill folder holds `metadata.json` plus two append-only JSON Lines logs, written by
`actions/format/utils/log_jsonl.py`: `action_logs.jsonl` (every action) and
`vote_event_logs.jsonl` (every roll call). Their purpose is "what's new since yesterday":
the nightly scrape is the whole dataset, and each new entry is appended once, stamped with
`first_seen` = the raw scrape's **commit time** (not the formatter's run time), so `git diff`
of a night is exactly the new lines. Lines are never edited or reordered. A vote whose
substance changes later is appended again under the same `id`, so the last line always matches
the latest scrape: each bill's votes are checked once per scrape, nothing is logged for a vote
whose last line is in tonight's scrape (some scrapes hold two versions of one vote, which
flip-flopped A, B, A nightly), else a changed version is logged even if it repeats an earlier
one (a real revert). `SCRAPER_FAILURES` in `log_jsonl.py` skips known per-state scraper
failures (ND "Service Unavailable" / "Proxy Error" voters, TN roll calls gone empty; delete an entry when
OpenStates fixes it; details in Tamara's private notes). An action the scraper rewords (MT "(H) First Reading" →
"(H) 1st Reading") is appended under the paired action's `id` when the previous scrape
(`metadata.json`) and tonight's have the same count on that date + chamber with unchanged
actions in the same order (`find_rewordings`). Readers take the last line per `id`; an action
keeps its first line's `first_seen`, a vote its correction's. A vote is also one vote with an
earlier line under another id when both carry the same `dedupe_key` (not CA's, a list
position), or the same identifier, day and motion; different keys of one form (same website,
or neither a URL) are two votes even under one id; a key that changed form (NC `[H]-285` to a
URL) is a rename (writer `_find_vote` and reader `logs_jsonl.rs` `vote_identity` share the rule;
IL's 2026-12-05 re-scrape had logged 7,082 renamed committee motions as second votes, which
the audit counted twice). **Every bill is processed every
night** (the old "same action count → skip the bill" shortcut is gone: it lost GA's new
cosponsors, versions and title fixes): every scraped action is checked against the log, not
`metadata.json` (so the other chamber's identically worded action is logged), and
`metadata.json` is rewritten only when it changed, with three guards (`utils/bill_guards.py`):
(a) an empty field (title, sponsors, actions, versions, documents, abstracts, other titles,
subjects, sources) keeps last night's value, listed in `.windycivi/errors/kept_empty_fields.json`
(IL abstracts gone since 2026-07-13, KY sponsors since 2026-08-20); (b) whitespace-only
description changes are the same action (`merge_actions`); (c) a field empty tonight on more than
50% of the ≥20 bills that had it prints a `::warning::` and writes
`.windycivi/errors/field_regressions.json` (one entry per field: state, night, field,
bills_lost, bills_had) for the daily audit; the run goes on; (d) signs that a state's vote
`dedupe_key` stopped meaning one roll call (renamed on the same website, or now naming another
vote: `log_jsonl.vote_key_finding`) print a `::warning::` and go to
`.windycivi/errors/vote_key_changes.json` for 7 days (50 per kind per night, plus a count), which
the daily digest reads from every session's data repo. Votes are
deduped by `dedupe_key` (not CA's), else roll-call `identifier` + day + motion (VA and MT reuse one
identifier across different votes), else date + motion + chamber + counts; there is no "newer than the newest vote" gate any more (it silently lost late
votes). Line schemas: `actions/format/schemas/action_log.schema.json` /
`vote_event_log.schema.json` (copies in `/schemas`). Full reference: "Action and vote
logs" in `actions/format/docs/DATA_STRUCTURES.md`. Decisions and evidence:
Tamara's private notes (`briefs/jsonl-logs.md`).

The **old layout** (`bills/<id>/logs/*.json`, one file per entry, plus symlinks to each
under `sessions/<s>/logs/`, made by the deleted `symlink_logs.py`) is still in the live
`govbot-data` repos until they're converted: first `python3 actions/format/backfill_logs.py
<repo> <raw-scraper-repo> --report-dir <dir>` (replays the raw scraper history; re-run cursor
kept in the report dir, not the repo), then `python3 actions/format/convert_logs.py <repo>`
(on a duplicate the backfilled line wins). Readers handle both layouts
through one helper each side (Rust: `actions/govbot/src/logs_jsonl.rs`; Python:
`log_jsonl.py`); the formatter refuses to write to an unconverted repo. Old action files
come in two shapes (`occurred_at`/`jurisdiction_id`/`classifications`, and OpenStates' own
`date`/`organization_id`/`classification`); readers accept both, conversion normalizes to
the first. Tests: `cd actions/format && python3 test_log_jsonl.py && python3 test_backfill_logs.py`;
`actions/govbot/tests/logs_layout_snaps.rs`.

**Data repo layouts (originals).** A repo is in one of two layouts, and `.windycivi/layout` says which.
Without that file it is the old layout (the govbot-history repos): each bill's `files/` folder (the documents as
the state sent them, and their `*_extracted.txt`) is on `main`, under the bill. A fresh repo has the file,
containing `two_branch`: `main` holds the data and each bill's `substance.jsonl` and never an original,
and the originals sit in `refs/govbot/files` at the same paths (`.../bills/<bill>/files/...`). That ref
isn't a branch, so no clone or checkout downloads it. It is only ever added to, never merged into `main`,
and pushed before `main` (`scripts/save.sh`), so `main` never points at an original the server lacks. A
repo switches layout only on the marker: extract and format stop on the ref or a pointer without it. A
repo still on a `files` branch (made fresh before the ref) stops until it's moved
(`actions/extract/scripts/files_ref_move.sh`). Every data repo `jurisdictions.py apply` creates gets
the marker in its first commit (`create_repo`; seed writes it for an older repo); `plan` warns about a data
repo that has none. Readers and site slices that look for originals on `main` find none in a fresh repo: that is
the layout, not missing data (`git fetch --depth 1 origin refs/govbot/files:refs/govbot/files`, then
`git show refs/govbot/files:<path>`, `<path>` being the `original.path` of a `substance.jsonl` line). Where it is
written for readers: the data repo template README, `llms.txt`, `actions/format/docs/DATA_STRUCTURES.md`;
the code is `actions/extract/utils/files_branch.py` and `two_branch.py`.

## Pages Dashboard

The GitHub Pages dashboard's topic taxonomy lives in `scripts/govbot-dashboard.yml`
(the canonical `tags:` config the deploy workflow runs `govbot tag` against). Its topic
names must stay in sync with the keyword fallback in `scripts/dashboard_tags.json`. See
`docs/src/about/index.md` (How it works) for the data flow (the old dashboard guide was removed); tagging in CI is incremental via
`scripts/filter_new_bills.py` + `scripts/tag_dashboard_repo.sh`. The deploy doesn't run `govbot clone all`: it clones every repo
`govbot clone --list --json` names with `scripts/clone_data_repos.sh`, one commit each and without the originals in `files/` (nothing
in the site build reads them; with them the runner ran out of disk). A clone that fails is named in the step summary; one that
is missing any file it asked for is moved to `repos.failed/` and not counted; reading an original in those clones fails instead of
downloading it. Each state's first repo is required (as in `govbot clone`): missing or empty on GitHub, it is an `::error::`.
Offline test: `scripts/test_clone_data_repos.py` (local repos over `file://`, `GOVBOT_CLONE_BASE_URL`; the summary is snapshotted in
`scripts/__snapshots__/clone_data_repos/summary.md`, `UPDATE_SNAPSHOTS=1` rewrites it).

**No page downloads every bill (performance).** `data.json` holds all ~180k bills (~75 MB raw / ~10 MB
gzipped) and is still built + published, but **no page fetches it**. `scripts/build_site_slices.py`
(deploy-docs.yml "Build per-page bill slices", every deploy incl. the fast path, ~5 s; offline test
`scripts/test_build_site_slices.py`) splits it into `docs/src/dashboard/bills/`: **`index.json`** (~16 KB gz:
jurisdictions, `counts`, topics, `recent` = newest 3 full records per jurisdiction) — read by the homepage's
recent bills, the legislation map/list/detail card/Recent strip and search's name lookup; **`<state>.json`**
— one jurisdiction's full records, fetched by legislation's `loadState(code)` only when that state's catalog
opens (cached; `eeApplyFilter` now returns a promise and rebuilds the topic/session/chamber options per state
via `rebuildFilterOptions`), including `#bill=<key>` deep links (state parsed from the key) and
`#state=<code>&q=<text>` (used by hearings' bill chips and search's legislator results); a bare `#q=` with no
state redirects to `search.html#q=`; **`il_recent.json`** — IL bills active in the last 200 days, for the
elections page's Springfield tabs; **`search/<state>.json`** — a lean `[state, session, id, title, sponsors, tag ids]`
index, one file per jurisdiction, that `search.html` fetches only once someone searches (focus or first
keystroke, or a `#q=` link) and indexes 1,500 rows per task so typing never freezes; results fill in as
pieces land, concatenated in jurisdiction order (the old single file's order), so counts and order match
the old 28 MB `search.json` exactly (bill search text is built once per row). Small samples built from the committed sample `data.json` are committed for local dev.
Measured with real data: homepage 9 s → ~1 s, legislation 4.7 s → <1 s, elections 7 s → ~1 s, JS memory
~110 MB → under 10 MB. **Homepage runtime:** the Social-bots feed fetches its posts (~3 MB + Bluesky calls) only once its slide is
the active one *and* the carousel is on screen, and its scroll loop fully stops whenever it can't be seen
(off-screen, tab hidden, other slide, hover) — `kick()` restarts it — and measures the loop length once, not
per frame. The firehose robot's glow and the timeline's "now" dot animate only `transform`/`opacity` (they
used to animate `filter`/`box-shadow`, a repaint every frame), and the cursor-chat caret blinks only while
its bubble shows. mdbook's docs-search scripts + ~600 KB `searchindex.json` load only on doc pages, not the
homepage (`index.hbs` loader skips `.gb-landing`).

**Chicago City Council, the first city (Nov 2026).** `scripts/build_chicago_matters.py` (deploy-docs.yml "Add
Chicago City Council legislation", full path only, right after the bill data build; ~45 s, ~53 requests) adds every
matter introduced since the 2023 council term began (May 15, 2023; ~26,200: ordinances, orders, resolutions, appointments,
executive orders, claims) from the City Clerk's keyless eLMS API (`api.chicityclerkelms.chicago.gov/matter`) to
`data.json` as jurisdiction **`chi`** ("Chicago City Council", session `2023-2027` for now, chamber `council`; the nightly chi-council data covers every session from 2023, one per term). The Clerk's
**routine** matters (parking permits, vehicle-damage claims, commendations; ~20,200) carry `"aux": true`:
`build_site_slices.py` writes them to **`bills/chi_aux.json`** (index `aux_counts`), out of `counts`, `recent` and
the search index, and legislation's Chicago catalog shows them under an **"Auxiliary" tab** beside "Legislation"
(`#cat-tabs`, `openCatalogTab` / `syncCatTabs`, fetched only when the tab opens; a `#bill=` link to an auxiliary item
opens that tab under its card). The CSV downloads include both. Plain communications/reports are left out. Each record has the state-bill shape: the filing sponsor flipped to "First
Last" (offices like "Dept./Agency" dropped), the Clerk's status as the latest action ("Passed", "In Committee:
Referred"; a step dated in the future reads "Filed with the Clerk" on the filing date), the Clerk's matter page as
`url`, and the same keyword topic tags (`dashboard_tags.json`) on the title + the Clerk's category. Idempotent
(replaces existing `chi` records), fail-soft (an outage leaves `data.json` without Chicago). Offline-tested:
`python3 scripts/test_build_chicago_matters.py` (fixture `scripts/__snapshots__/chicago/matters_page.json`). On
legislation.html Chicago rides with the territories (`EE_TERR`, chip "CHI", list kind "City", label "Federal,
territories & cities"); its bill card links "Official Chicago City Clerk site", skips the govbot-data metadata fetch,
the govbot-record and Open States links, and shows a city timeline (`CITY_STAGES`: Filed → Committee → Council vote →
Final action, read from the Clerk's status). The slices, search index and CSV downloads needed no change.

**Download the data (Dec 2026: moved to the Download page, `download/#data`).** The panel described below now lives as the `#data` section of `docs/src/download/index.md` (no install: the all-bills zip, the multi-state picker, developer files, column guide, CC BY 4.0 note; styles `.gl-data-*` in `mdbook-civic.css`, picker in `landing.js`, which reads names/rows/bytes from `downloads/manifest.json` once the section nears the screen). Explore Legislation keeps only the hero pill, now a link to it (`#dl-open`), and the per-state catalog download (`#dl-cat`); its old `#download` hash forwards to `../download/#data`. The header's Data menu, the footer, About's FAQ, README and LICENSE-DATA link the new spot. This is a step toward moving the search/catalog pages to their own site. What follows is the original panel's description (still accurate for the files and the picker's rules). Anyone can take the bill data: a **"Download the
data"** pill in legislation.html's hero (`#dl-open`, `.is-rainbow`: a 3px border in six colours —
`--dl-rainbow`: #5EBD3E, #FFB900, #F78200, #E23838, #973999, #009CDF — that travels around it, a spinning
conic gradient behind a page-coloured inner layer, transform-only, paused while a panel is open, still
under reduced motion) opens a panel (`#dl-overlay`, a
`.modal-overlay`; `#download` deep-links to it — the header's **Data ▾ → "Download bill data"** item in
`docs/theme/header.html` points there; closing strips the hash; Escape closes it before the catalog).
**For spreadsheets:** all bills as one zipped CSV and a **multi-state picker** ("Pick states": a filterable
checkbox list with flags + bill counts, `#dl-st-list` / `dlPicked`; the open state starts ticked; the line under
the button names the picks (up to 3, then "N states") with their bills and MB from `downloads/manifest.json`,
fetched only when the panel opens). One state downloads its pre-built `bills-<code>.csv` as is; several are
fetched and **joined into one CSV in the browser** (`dlDownloadPicked`: `text()` drops each BOM, every file
after the first drops its header line, one BOM is put back) → `govbot-bills-<codes|N-states>-<date>.csv`. **For developers:** `data.json`,
`bills/<code>.json`, the manifest, the `govbot-data` repos (full per-bill records via `govbot clone` /
DuckDB), `catalog.json` / `llms.txt`, and a copyable curl + pandas snippet. A column guide (expanded by
default), a six-colour divider (`.dl-rule`, the same six hues), the source
and the **CC BY 4.0** notice ("credit Govbot (Chi Hack Night)"; `LICENSE-DATA` at the repo root) close the
panel. In a state's catalog popup **one** rainbow download pill (`#dl-cat`, the same moving six-colour
border as the hero pill; its inner layer uses the card's `--dl-fill`) reads "Download all <State> bills (CSV)" and
downloads the pre-built file, and once a search/filter narrows the list it reads "Download these N bills (CSV)"
and builds that CSV in the browser from the rows on screen (`downloadCatalog` → `billsToCsv` / `csvCell`, a Blob —
no extra fetch). The hero pill's border pauses while a panel or the catalog covers it; the catalog's pauses
while a bill card covers it. The files are built every
deploy by `scripts/build_site_slices.py --downloads-dir docs/src/dashboard/downloads` (`build_downloads`,
pure; the "Build per-page bill slices and downloads" step): `bills-<code>.csv` per jurisdiction,
`govbot-bills-all.csv.zip` (all ~182k bills, ~10 MB; 70 MB unzipped, well under Excel's row limit) with
`README.txt`, `README.txt`, `manifest.json`. CSV rules (Python and JS must match): columns `CSV_COLUMNS`,
UTF-8 **BOM** + CRLF, lists joined with "; ", a Govbot link per bill (`bill_key` mirrors `GB.billKey`),
and a **formula guard** — a cell starting with = + - @ (e.g. NH's "==CANCELLED==" actions) gets a leading
' so a spreadsheet can't run it; JSON stays exactly raw. The zip carries a fixed timestamp (same data →
same bytes). `downloads/` is **gitignored** (the repo's root `.gitignore` already ignores `downloads/`) —
a build artifact like the legislator photos, published by mdbook. Offline-tested in
`scripts/test_build_site_slices.py`.

**"Skip to content" on every page.** `govbot-shell.js` puts a `.gb-skip` link first inside `<header class="gb-header">` (so it sits in the banner landmark, not loose on `<body>`)
(styled in `govbot.css`, shown only while it has keyboard focus) on every page that has the shared header,
including Govbot Public Hearings, which loads this script by full address. Its target is the page's `<main>`,
else the first block after the header and drawer (`tabindex=-1`, `.gb-skip-target`); it moves focus without
changing the address, since pages read their own `#hash` links. A page with its own skip link (Know Your
Ballot's `.kyb-skip`) keeps it. `ACCESSIBILITY.md` (GitHub's Accessibility tab) says what the site does,
its known limits and how to report a barrier (chn.govbot@gmail.com or the "Accessibility barrier" issue form).
**Clear (×) in every search box.** Desktop browsers draw their own ×, iPhones don't, so `govbot-shell.js`
adds one Govbot × (`.gb-clear`, styled in `govbot.css`, which hides the native one) to every
`input[type=search]` on every page — header, drawer, the dashboards' boxes, search.html and mdbook's doc
search. It's an absolutely placed **sibling** of the input (no wrapper, so no page layout changes), shown
while the box has text and placed over its right edge on input/focus/resize/hashchange/load; boxes built
later (elections' `#cm-search` / `#gm-search`) join on first focus. Clicking it empties the box and fires
`input` (+ `keyup` for mdbook's search) so each page's own filter resets.
**Long bill summaries scroll.** In legislation's bill modal, "What is this bill about" (`.m-plain`) is
capped at 240px (200px on phones) with a blue scrollbar; one that actually overflows also gets a blue
left edge (`.is-scroll`, set after layout) because phone scrollbars only show while scrolling.

**Link colour.** Blue text and links use `--gb-link` (`govbot.css`: `#8AB4FF` dark, `#1747C9` light —
~9:1 / ~7:1), not `--gb-blue-hi`, which is too dim on the dark page; the legislation bill modal's links
(`.m-links a`) are also bolder and underlined, and its "Share this bill" pill has a 2px full-contrast
border. The homepage Legislation slide's accent (`--pc`) uses `--gb-link` too.
**Opening a bill opens its state's catalog underneath** (`openBillInCatalog` in legislation.html — used by
the map detail rows, the Recent strip and `#bill=` deep links), so closing the bill leaves the reader in
that state's bills; a second Escape / ✕ closes the catalog. **The catalog shows 10 bills at a time**
(`PAGE_SIZE = 10`): a "Show 10 more" outline button appends the next 10 rows without rebuilding or
re-sorting the table (`appendRows` / `syncMore` in `renderTable`), so a 25k-bill state stays quick.
**Unlisted sponsors on the homepage:** the territories (Northern Mariana Islands, Guam, Virgin Islands)
have no Open States roster, so their sponsors never resolve; `landing.js` still pictures a sponsor with
neutral initials when the name reads like a person (`personName`: "Sablan, JP" → "JP Sablan"; anything
matching `NOT_A_PERSON` — committee, Senate, House, Rules… — is left out). No photo is guessed for them.

**Scrapers are paused on purpose (migration).** Since 2026-09-30 (PR #180) the OpenStates scrapers are
paused while the team moves scraping to a new system (one repo pair per session, from
`actions/pipeline-manager/jurisdictions.yml`; `check-sessions.yml` and `apply.py` are gone) —
so bills filed after that are expected to be missing (e.g. Illinois, out of session, newest bill
2026-09-24). Don't "fix" a paused state by unpausing it. A volunteer's ilga.gov comparison produced an
Illinois field-completeness / accuracy audit: `actions/openstates-scrape-audits/internal/il_field_audit.py`
(report in `internal/audit_output/`; values match ilga.gov, but the synopsis and statutes amended are never
stored). Illinois Executive Orders and Joint Session Resolutions are not collected by design (the OpenStates
`il` scraper doesn't scrape them). Notes: Tamara's private notes (`states/il.md`).

**Shared helpers, one copy.** `docs/src/dashboard/assets/govbot-utils.js` (plain ES5, `window.GB`) holds
the small functions several pages used to copy-paste: `GB.billKey` (the `state~session~id` key behind every
`legislation.html#bill=` link), `GB.matchLegislator(roster, name)` (sponsor → one `people.json` legislator,
Jr./Sr. suffix stripping + two-word-surname fallback, never guesses) and `GB.formatAsOf` (the "Data as of …
UTC (… CDT)" label). Each dashboard loads it right before its own inline script; `docs/theme/index.hbs` loads
it before `landing.js`. Change these there, not in a page. The retired features' code (legislation's charts /
tooltip / "pending jurisdictions" note, elections' old Illinois county finder, ballot/ward filters and corner
flag, and the old tab-bar / brandbar / theme-pill CSS on every page) was deleted — don't look for it.

**Civic redesign (in progress).** The dashboard is being revamped into a dark-mode-first
"civic institution" per a design brief (now in Tamara's private notes). **Brand colour = the Chicago flag's sky
blue, with its red stars as the accent** (Nov 2026; before that a green, before that gold): `govbot.css`
defines `--gb-primary` (dark `#6CC4EE` / light `#0A5F91`), `--gb-primary-hi` (`#B3DDF2`, the flag's
own blue / `#07476E`), `--gb-on-primary` (text on a primary fill: `#04121C` dark / white light),
`--gb-red` (`#FF4F5E` / `#CE0F2D`), a cool-white light page (`#F4F8FB`) and `--gb-glow-primary`, and **`--gb-gold`, `--gb-gold-hi` and
`--gb-glow-gold` are now aliases of them** — so wherever this document says "gold" or "green" for a brand accent
(buttons, overlines, pulses, the mini-date band, map bases, stat numerals…) it renders Chicago blue (the Liberty hero, Capitol art, favicon and legislation heat-map
ramp were hue-remapped from green to blue too). Role map:
brand + Hearings = Chicago blue; Legislation = blue; **Illinois Elections = amber** (`--gb-amber` /
`--gb-amber-hi`: its menu accent, homepage slide and Chicago-map selection outline); the per-race
**locator mini-maps keep the classic look — a GOLD outline/base with the GREEN highlighted district** —
via their own `--rm-gold` (the pre-rebrand gold, `#D6A84F` dark / `#A9791F` light, set on `.race-map`),
since `--gb-gold` is now green; "live" / "comment open" status marks stay `--gb-green`. The Liberty
(`liberty-hero.webp`) and **Illinois Capitol**
(`il-capitol-building.png`, deepened with a CSS `brightness`/`saturate` filter in light mode so the line
art stays crisp; the waving flag overlay is unchanged) heroes were recoloured to green in place
(a hue remap of their gold pixels, keeping value + alpha; the gold originals are in git history), the
legislation US heat-map ramp is green, and the gavel favicon (now also on the mdbook docs pages) is green.
On the light-mode homepage the statue stands in a deep-green "night" panel (`.gl-art`) because her pale
line-art highlights wash out on a light page. **No dimmed text anywhere (per request):** in `govbot.css` the secondary/muted text tokens
(`--gb-text-2`, `--gb-text-muted`, and the legacy `--text-secondary`/`--text-muted` aliases) equal
`--gb-text` in both themes, so every page's "secondary" copy — header nav, the homepage's 4 metric cards,
captions, labels — reads at full contrast; only input placeholders keep a lighter `--gb-placeholder`
(a global `::placeholder` rule) so a hint never looks like typed text. Page-level dimming was removed too
(the hearings tagline's alpha, canceled-hearing row opacity, jump-pill counts, the architecture diagram's
`--node-sub`, the map zoom-% labels, the homepage sticky-note signatures). Header nav hover / current page
now show a green underline (they used to brighten from grey). The one deliberate exception is the
homepage carousel's peeking neighbour slides, faded so the active slide reads as active. Shared design system lives in
`docs/src/dashboard/assets/govbot.css` (dark-first tokens + components; legacy token names like
`--page`/`--series-N` are aliased to the civic palette so unmigrated inline page CSS reskins
automatically) and `docs/src/dashboard/assets/govbot-shell.js` (theme menu, light by default — see "Theme" under Site structure,
mobile nav drawer, back-to-top, global search, and the global-nav mega-menu dropdowns).
The shared CSS also provides designed **state** components — `.gb-state` (empty / no-results /
`.gb-state--error`, with an icon, message and a recovery action) and `.gb-loading` + `.gb-spinner`
— used for the loading/empty/error states on the legislation, elections and hearings pages
(the empty state's "Clear filters" button reuses each page's `#f-clear`), and a **mega-menu**
(`.gb-nav-item`/`.gb-mega`) on the Homepage nav (Explore / Follow / Data dropdowns, hover on
desktop + click, Escape/outside-click to close; the mobile drawer mirrors the same nav — see below). `docs/src/dashboard/index.html` **was** the
**Homepage** — it is now a redirect to the site root, and the pieces described below (the Liberty hero,
the live recent-activity / hearings / election cards with sponsor chips, and the firehose animation) were
ported to the root landing (`docs/src/readme.md` + `docs/theme/landing.js`, see "The site root…" below).
As originally built it was the landing page (a realistic golden wireframe Lady Liberty raster hero, `assets/liberty-hero.webp`, its background keyed to true transparency — the low-alpha (~10–22) background pixels were zeroed so no faint grey box composites onto the light hero; behind her a soft dark halo `.liberty::before` (deeper in light mode) plus a radial edge-mask on the image keep the gold statue **prominent in light mode** and drop cleanly onto the dark hero; the header logo is Erin Grumieaux's full-body robot (`assets/govbot/govbot-body.webp`); "What do you want to know?" cards,
live "What's happening now" fetched fail-soft from `data.json`/`hearings.json`/`elections.json`).
The homepage's **"Recent legislative activity"** card shows **one bill per state** (up to 4) as rich
`.activity-row.rich` rows — each row's head line carries the **state + bill number** (`.tag`) and
the **bill's title on the same line** (`.ar-idtitle` wraps the `.tag` + `.ar-title`, the title
`Title-Cased` by a shared `titleCase()` helper so ALL-CAPS legislative titles like "AN ACT
CONCERNING…" read as "An Act Concerning…", minor words kept lowercase, existing acronyms preserved
in mixed-case titles), with the latest recorded action demoted to a secondary muted `.desc` line
beneath (falling back to the action as the title when a bill has no title), and each is an
**alternating card**
(on the root landing, consecutive rows alternate a full 4-sided **green / gold** border — green
`--gb-primary`, gold the landing-only true-gold `--gl-fgold` (the brand `--gb-gold` is green) — via a
per-row `--ar-c` set on `:nth-of-type(even)`, with a faint matching tint and a 16px gap between
rows, so bills read as distinct blocks) that **links to that exact
bill's card** via `legislation.html#bill=<state~session~id>` (a plain `#q=<id>` would surface every
state's same-numbered bill; the unique key opens just the one — `billKey` here matches `billKey` +
the `#bill=` branch of `applyDeepLink` in legislation.html, which calls `openDetails` on the
matching bill — and the `#bill=` branch first opens that bill's **state catalog** (`eeApplyFilter`) underneath,
so closing the bill leaves the reader in that state's bills; this applies to every `#bill=` link —
homepage rows, Springfield cards, search results, shared links). Each row carries the bill's topic tags (`.ar-topic` chips) plus its sponsors as
**sponsor avatar chips** (`.ar-av`, name + party letter, first 3 then
"+N more"). Every sponsor that resolves to a real legislator (or that has a vendored photo) is
pictured: a **vendored headshot** when we have one, otherwise a **party-tinted initials monogram**
(`initialsOf` = first + last initial, in the party-colored circle). The headshot `<img>` overlays
the initials, so a runtime image error just drops the `<img>` and reveals the initials underneath
(the sponsor chip stays). An unresolved non-person string (e.g. a committee) with no photo is skipped
(still counted in "+N more", which counts resolved sponsors beyond the 3 shown). The card just shows
the newest bill per state (no photographed-bill preference); a state whose sponsors have no photo
shows their initials monograms + name + party. **The photo step and the card must pick the same
bills:** each state's newest bill by (`latest_action`, `id`) — the order `bills/index.json` stores — with
states listed newest-first and ties broken by state code (`onscreen_bills` in the script, the `heads` sort
in `landing.js`). Many bills share a date; when the two broke ties differently, photos were fetched for
bills the homepage never showed. Wikimedia lookups retry a 429/503 politely (Retry-After, ≤10 s).
**Incomplete certificate chains:** some legislature sites (Michigan House, Ohio, Utah, Mississippi,
Connecticut as of 2026) send their certificate without the intermediate that links it to a trusted root;
browsers fetch it from the certificate's "CA Issuers" address, Python refused the site. `default_fetch` now
does what the browser does, only after an "unable to get local issuer certificate" error (`_open_image` →
`_aia_context`): it reads (never trusts) the site's certificate to get that address (`ca_issuers_url`, a
byte search for the AIA field — no new dependency), downloads the intermediate, and retries with Python's
default verified context plus that one certificate and **partial-chain trust off** (`verified_context_with`),
so the chain must still reach a system root and the hostname is checked — a forged intermediate fails.
Cached per host (a network blip isn't cached, so the next request retries), fail-soft. This unlocked
~350 Open States photo URLs. Image downloads from non-Wikimedia hosts send the plain project name
`chihacknight-civic-data/1.0` (`_IMAGE_UA`): Illinois' `cdn.ilga.gov` (~175 legislator photos) and
Michigan's site answer 403 to any User-Agent containing "bot" or a URL; Wikimedia hosts keep the contact
UA `_UA` its policy asks for. Tested offline against the
real Michigan + DigiCert certificates in `scripts/__snapshots__/certs/`. Party + full name are resolved from `people.json` with the same matcher
legislation.html uses (`matchLeg`, surname-only / "Surname, F" / "First Last", never guessing an
ambiguous surname). **Photos are vendored at deploy, never committed** by
`scripts/fetch_sponsor_photos.py` (deploy-docs.yml, "Vendor sponsor photos for on-screen bills",
after `data.json` is built) — only for the sponsors of the on-screen bills (newest 1/state, small
cap), **including federal**: the `data/us` Congress roster is aliased to `usa` (data.json's federal
state code) and those entries are keyed in the manifest by the **raw sponsor name** and aliased to the
roster full name (people.json now carries Congress under `usa`, so the landing's `photoPath` tries the
resolved full name, then the raw name); the Wikipedia guard, which needs a
state for state bills, instead requires a distinctly-federal congressional role phrase for `usa`. Into
`docs/src/dashboard/assets/legislators/` + a manifest `legislator_images.json`
(`{"<state>:<full name lower>": "assets/legislators/<file>"}` — the frontend's lookup key). Both the
image dir and the manifest are **`.gitignore`d build artifacts** — fetched during the Pages build,
published by mdbook with the site, so no photo dump lands in git. It tries **three public sources in
order, falling back if the last found none**: (1) the Open States CC0 `image:` URL (a **hardened**
retrying downloader — `default_fetch` sends a same-origin `Referer` + an image `Accept` so the
hotlink-averse legislature/CMS hosts that serve most of these URLs return the photo instead of a 403,
and rejects a non-image body via `is_image_bytes` magic-number sniffing, so an HTML block/login page
returned with a 200 is discarded and the next source is tried rather than a broken "photo" written),
then (2) a **Wikipedia** article page thumbnail, accepted only when the page summary confidently
ties the person to that state's legislature (`wiki_thumbnail` → `_wiki_thumb_if_confident`: a
legislative-role word *and* the state name must appear, the person's **surname** must appear, and it
must not be a disambiguation page — federal uses a distinctly-congressional role phrase instead of a
state — otherwise no photo, so a namesake's face is never attached). The Wikipedia step does **two**
guarded lookups: the exact `Full_Name` page, then — since many legislators live at a disambiguated
title like "Jane Roe (politician)" the exact lookup misses — Wikipedia's own **search API**
(`rest.php/v1/search/page` for the name + state + a legislature/congress hint; a real API, not
screen-scraping), guarding each of the top hits with the same confidence gate. Then (3) a **Wikimedia
Commons image search** (`commons_thumbnail`: the Commons `list=search` API over the File namespace,
`commons.wikimedia.org/w/api.php`, iiurlwidth thumbnail) — a real keyless image-search API, **not** a
scrape of a search engine's results page — which reaches the many state legislators who have a
Commons portrait but **no Wikipedia article**. A Commons hit is kept only when the file's **own
metadata** (title + description + categories) carries **both name tokens (given + surname)** *and* a
state/legislature signal (the state name or a legislative role word; federal: a congressional role
phrase), and only for raster files (`_RASTER_MIMES` — an SVG signature or a PDF is skipped) — the same
"never attach the wrong face" gate. Together, the Wikipedia + Commons searches are the TOS-safe form of
"search the web for the sponsor's photo": every source is a documented public API, never a scraped
search-engine result page (which would break constantly and violate ToS, the same rule the elections
pipeline follows in using Google News' public RSS rather than scraping). Reuses the
`/tmp/openstates-people` checkout from the roster step; fully fail-soft (no checkout / every source
fails → that sponsor just isn't pictured).
Offline-tested with injected fetch/wiki/commons functions: `python3 scripts/test_fetch_sponsor_photos.py`.

**Explore Legislation is its own site (Dec 2026)**: [Govbot Explore Bills](https://explorebills.getgovbot.org/), repo
`frankies2727/govbot-explore-bills` (the page and the builders for the summaries only it shows moved there with their
history: `build_il_summaries.py` — the Illinois "Synopsis as introduced" — and `build_bill_summaries.py` — the MI/TN/ID/LA
official summaries; its CLAUDE.md holds the page notes). It deploys on GitHub Pages in about a minute and refreshes the
summaries twice a day, after this repo's scheduled builds. Here, `dashboard/legislation.html` is a forwarder that keeps
the hash (`#bill=`, `#state=`, `#q=`); the header, drawer, footer, homepage rows, Made With Govbot, Download page, search
results, the archived elections page and each CSV row's link point at the new site. **Govbot still builds and publishes
the bill data that page reads**, by full address: `bills/` (index, per-state, `chi_aux`, search), `people.json`, `flags/`
and `downloads/` — keep those paths and shapes stable (a change lands here first). It also reads `bills/index.json`'s
`repos` map to find each bill's data repo. The page notes below that describe `legislation.html` (the map, catalog, bill
card, book animation, deep links) now describe that site's `site/index.html`. The Illinois synopses had been empty since
the reorg: ilga.gov sends an incomplete certificate chain and answers 403 to a User-Agent containing "bot" or a URL; the
new repo fixes both. `actions/scrape-elections/main.py` still links Springfield bills to `legislation.html#bill=` (the
forwarder carries them).

The **"Next hearings open to comment"** card renders each date as a little
**calendar figure** (`.mini-date`: a gold month band with two binding rings, a big day numeral, and
the weekday + year, e.g. "Sun · 2026") and labels each hearing's jurisdiction with its **full
name, never an abbreviation** (a shared code→name `JURIS` map + `jurisName()` helper, `us` →
"USA (Federal)"). The homepage's **closing section** ("From the firehose to
the point.", `#stream`, no sub-copy under the heading) is a self-contained **canvas animation**
("chaos becomes understandable"): a
chaotic stream of raw government records (bills, hearings, votes, ballots, filings — muted, tilted
scraps) flows in from the left into the **Govbot hub** (Erin's full-body robot, cut out transparent as
`assets/govbot/govbot-body.webp` so it drops onto the dark panel, overlaid as a DOM `.stream-bot` centred on
the canvas hub and captioned with a gold **"Govbot"** wordmark, `.stream-bot-name`, positioned out
of flow so the robot stays dead-centre on the hub), which emits clean colour-coded packets
into orderly labeled **topic lanes** on the right (AI + data centers, education, housing, healthcare,
labor, transportation, …and more). Palette read live from the CSS tokens (re-read on theme flip),
`prefers-reduced-motion` renders a single static composed frame, an IntersectionObserver + the tab's
visibility gate the rAF loop, and a `SPEED` factor (0.7) scales `dt` so the whole flow runs a bit
slower. The **mobile** branch keeps the same desktop framing — chaos on the left, hub near the
middle-left (not tucked hard against the edge), the sorted topic lanes with their full labels on the
right, and **both bottom captions** ("Raw government activity" / "Understandable topics") kept visible
— on a **taller** figure (440px under 620px) with the lanes stopping higher (laneTop/laneBottom) so
the captions have room and nothing is cropped. The hub is the same full-body logo the header uses.
The "What do you want to know?" section header carries no sub-copy (the "One clear next step…" aside
was removed).
Pages migrate to the shared system one at a time; the old per-page "New Design" skins + toggle
are retired as each page is migrated. `legislation.html` opens with an **"Explore by place" entry**
(`#explore-entry`, `renderExplore()`): a **Map view / List view** toggle over the whole country. The
**map** is a geographic **US heat-map choropleth** — real per-state SVG paths from
`assets/us-states.json` (50 states + DC, Alaska/Hawaii insets; committed, fetched fail-soft), each
state **shaded by its real bill count** from `countBillsByState()` bucketed into gold tiers by
quantile, gold outlines, the selected state **pulsing** (`.ee-st.is-sel` / `@keyframes ee-pulse`),
(the scale, Dec 2026: `EE_FILL` #3A4253 → #2A74A8 → #64BFEE → #D2EEFC on the fixed dark viewport, each step ≥ 1.7:1 from the next and the quietest 1.9:1 from the background; states edged in the background colour; the selected state drawn last with a white outline over a dark halo; the territory/city chips reuse `EE_FILL` with text ≥ 5:1) and a **diagonal-hatch** `<pattern>` for jurisdictions not in the current dataset — those
untracked states (e.g. Texas) are **clickable too**: their detail card shows just the state name
(`eeNameFor` falls back to the map's own name, since `stateNames` only holds tracked states), the
"Not yet tracked" pill and a **"Coming soon..."** block (`#ee-d-soon`), hiding the count, recent
activity and "Open bills" button. It has **zoom + pan**
(± / reset buttons, wheel-zoom, drag-to-pan with clamping; the zoom controls sit inside the pan
surface so their `pointerdown` is skipped by the pan handler) and a live zoom-%. **Federal (USA) and
the four territories** (Guam, PR, USVI, N. Mariana) ride as clickable heat chips below the map (the
50-state geography can't hold them). Clicking any state/chip previews it in a **detail card** —
jurisdiction name, its **bill count**, and its **recent legislative activity** (real bills for that
code, newest→oldest, click → bill modal) — and "Open all N bills" (or a list-card click) applies
`state.filters.states` and switches the page into **results mode** (see below). The map's pan is
capture-free (an `eeDidDrag` threshold flag distinguishes a drag from a click) so **selecting a state
works while zoomed in**; switching to **list view** hides the map column entirely (`eeSetView` toggles
`#ee-mapcol[hidden]`; a `.ee-mapcol[hidden]{display:none}` rule is required — the author `display:flex`
would otherwise beat `[hidden]` and leave the map visible in list view). The
**list view** is a
flag-forward grid of jurisdiction cards (committed `flags/<code>.png`, `us.png` for federal), click →
same filter. A **Sort dropdown** (`#ee-sort`, `eeSort`, top-right of the list panel) reorders the cards:
**A–Z (Federal first)** — the default, USA pinned first then everything alphabetical — plus Z–A, Most
bills, Fewest bills (`eeBuildList` re-runs on change). A single **"N bills Govbot is tracking"**
scorecard sits in the head.
The whole entry uses the shared `govbot.css` tokens so it adapts light/dark (the map viewport stays a
fixed dark surface in both themes so the heat encoding reads); fail-soft — if the paths file doesn't
load the entry stays hidden and the rest of the page is unaffected. Below it, the classic
"Recent activity" card strip remains
(`#recent-list`, newest recorded actions, unfiltered, click → bill modal — capped at
`RECENT_PER_STATE` (2) per jurisdiction so one busy state can't monopolize the strip, up to
`RECENT_MAX` (12) cards; each card wears a full 2px border that **alternates blue (`--series-1`) / true
gold (`--rc-gold`, `#E5B94E` dark / `#8A6100` light) each time the state changes** (`renderRecent` sets
`.is-gold`, so neighbouring states differ and a state's two cards match when adjacent) and shows the state badge · bill id (`.rc-id`, full-contrast bold text, never dimmed — it used to be small blue) · relative date · title · latest
action · the bill's **topic chips** (`.rc-tags`, colored dots from `state.tagColor`, omitted when a
bill has no tags); a gold `.recent-toggle` "Show / Hide recent activity" pill in the section
head **is always visible and toggles the strip open/closed at any time** (`toggleRecent()` flips a
`recentPref` override that beats the default), so a reader can collapse it even without searching.
Its **default** is expanded while browsing and **collapsed while a search query is active** (an
unfiltered strip that would compete with the results); `syncRecentCollapse()` reads that default and
resets `recentPref` whenever the search state flips, so a fresh search starts collapsed and clearing
it restores the expanded default, while the pill's explicit choice sticks in between. While searching
the **whole section header** (`.recent-toggleable .section-head-lite`) is also a click target (the
pill `stopPropagation`s so it isn't double-toggled). Below Recent activity, above the analytics, sits **one** search-and-filter block
(`.explore-search`): a single search box (`#f-search`, "Search bills, sponsors, topics…", the
page's only bill search — the old top hero search and the per-table search box were consolidated
into this one). The **`#filters` block** (Topic multiselect `#f-tags` + Session/Chamber/date behind a
"More filters" `<details>` + Clear) **was moved out of `.explore-search` and into the results popup**
so a reader can filter one state's catalog in place (see the results-popup paragraph below). **There
is no State dropdown** — jurisdiction is picked from the map / list entry above; it drives
`state.filters.states`, which stays the underlying filter (`syncMultiSelects` guards for the removed
`#f-states`). The redundant
`.explore-hint` copy under the search box was removed (the placeholder already conveys it). **This
`.explore-search` block is currently `hidden`** (per request; it now holds only `#f-search`) — the
map's "Open all bills" flow drives the results — but its elements stay in the DOM so the search JS
keeps working. The
**"Overview & charts"** analytics block (tiles + jurisdiction/topic/month charts) was **removed**.
Clicking **"Open all N bills"** (or a list-card) **pops the filtered bills up as a card** over the
current screen rather than switching the page inline: `setMode()` (called from `render()`) toggles a
body-level **`#results-overlay`** (a `.results-overlay` mirroring the bill modal — `position:fixed`,
a solid dim — **no `backdrop-filter` blur**, which re-rendered the page behind on every scroll frame and
made a big state's catalog scroll at ~18 fps — `z-index:90`, `.results-overlay[hidden]{display:none}`)
whenever a filter/search is active, and adds `body.results-open` to lock scroll; the map entry + Recent
activity stay on screen as the dimmed backdrop, and the map's selected-state pulse (it animates a
`filter`, a repaint every frame) is paused while the catalog or a bill card covers it. The catalog
search text is built once per bill (`b._hay` / `b._hayN`), not on every keystroke, and **includes each
sponsor's roster full name** (`rosterSearchName`) plus a "First Last" flip of a "Last, First" name
(`flipName`) — sponsors are stored as "Aylward" (SD…), "K. Brown" (CO), "Rodric Bray" (IN, roster "Rod"),
"Hernandez, Joshua N." (NM), so a first- or full-name search used to miss them. When the stored name has a
first name/initial, the roster person's must start with the same letter (a former legislator is never
read as a current namesake); a surname shared by two legislators stays unresolved (never guessed). The text
is rebuilt once if `people.json` arrives after the first search (`b._hayFull`). Checked against live data
in every state: ~97% of person-sponsor mentions are findable by first name; the rest are shared surnames
(MS/SC/TN…), legislators no longer in the current roster, and the territories' initials-only names (MP). The popped `#results-card` (`.results-modal`) animates in with
`@keyframes results-pop`, carries an **X close button** (`#results-x`, top-right) and a
jurisdiction-named title (`resultsTitle` → "Wyoming bills (N)"). **Every sortable column header
carries a persistent sort arrow** — a muted up/down glyph (`.arrow.is-idle`, "⇅") when idle so the
column reads as sortable, and a bright single caret (`.arrow.is-active`, gold ▲/▼) plus `aria-sort`
on the actively-sorted column (the old "Click a column header to sort" subtitle was removed as
redundant). The card carries a sticky
**in-card search box** (`#results-search`) directly under its title that filters within the popped-up
catalog (e.g. just that one state's bills — the same `state.filters.search`, so the count in the title
tracks it live); it and the hidden hero box `#f-search` mirror each other via `reflectSearch()` (both
share one debounced input handler, each skipping the box being typed in so the cursor doesn't jump).
**Below the in-card search the catalog carries its own filter row** (the `#filters` block — Topic
multiselect `#f-tags`, plus Session / Chamber / Last-action-date behind a "More filters" `<details>`,
and a "Clear filters" `#f-clear` button; styled `.results-modal .filters` with a hairline under it).
It was moved out of the hidden `.explore-search` block into the results popup so a reader can narrow
one state's bills by topic/session/chamber/date; it drives the same `state.filters` as before and the
title count tracks it live. **Clear is jurisdiction-aware** (`clearBillFilters(keepState)` +
`inOpenCatalog()`): inside an open state catalog, Clear (the `#f-clear` button and the empty-state
"Clear filters") resets the catalog's own filters — topic/session/chamber/date **and** search — but
**keeps** `state.filters.states` so the popup stays open on that state (only clearing the state closes
back to the map); outside a catalog it's a full reset. `#f-clear`'s enabled state follows the context
(`catalogFiltersActive()` in a catalog, `anyFilterActive()` otherwise).
Opening a state (`eeApplyFilter`) starts its catalog fresh (clears topic/session/chamber/date/search);
Closing it — the X, a click on the
backdrop, or **Escape** (deferred to the bill modal when that is open above it) — calls `eeBackToMap`,
which clears `state.filters.states` (and the in-card search) so `setMode` hides the overlay. Its Title + latest-action cell
text is `--text-primary` (full-contrast, not dimmed). The "No bills match" empty state (`#empty`) now shows
**only when a filter/search is active and nothing matches** — `renderTable` hides it unless
`anyFilterActive()`. Both `.gb-state` and `.gb-loading` set `display:flex`, which (author CSS)
beats the UA `[hidden]{display:none}`, so the shared `govbot.css` now carries a
`.gb-state[hidden], .gb-loading[hidden] { display:none }` rule that re-asserts `[hidden]` for both
state components everywhere — without it the legislation empty state showed under a full table, the
**elections** page kept a *forever* "Loading Illinois & Chicago races…" spinner (its
`$("loading").hidden = true` never took) and a stray "No races match" box, and the hearings empty
state was a bare dashed box. **Opening the first bill of a visit plays a book-open flourish** (`playBookOpen`, once per visit via
`bookPlayed` — it holds the card back ~2.4s, so repeating it on every bill made moving between bills
slow; later bills open at once): an open book
drawn **entirely in CSS** (no raster — so no stray grey box, and the wordmark never clips) — a navy
gold-trimmed cover, two splayed cream page-faces around a spine valley, **colourful fore-edges down BOTH
sides** (`.side-l`/`.side-r`, the seven-colour blocks tilted with `rotateY(±30deg)`), **big colourful
sparkles** rising off the spread (`.spark`, `@keyframes book-twinkle`), and the full gold **"Govbot"**
wordmark below (`.book-wordmark`), with a soft warm halo (`.halo`) standing in for the old grey
backdrop — with **five cream pages** flipping over its spread in a
slow, staggered riffle (`.book-fx .pages > .page` p1–p5, hinged at the spine, a one-shot
`@keyframes book-page-flip` −14°→−166°; the veil holds ~2.4s so the whole
riffle plays before the card reveals), all over a dark veil (`.book-fx`, appended to `<body>` at a
z-index above both the bill modal and the results overlay so it always reads on top), then the details
card swings open
like a cover (`.book-open-in` → `@keyframes card-book-open`, a `rotateY` reveal). It's decorative —
skipped entirely under `prefers-reduced-motion` (the card just fades in) and guarded by `modalKey` so
a superseding open never disturbs the new card. The bill modal shows the topics (section heading
**"TOPIC(S)"**) as **colour-coded tags** (`.m-topic` — each tinted in its topic's `state.tagColor`
series colour with a matching dot, so a topic reads the same colour as in the table/recent strip)
**above** the Status section (moved up from below the sponsors). Below the topics it
leads with an inferred **status timeline** (Introduced → Committee → Passed House → Senate →
Governor, `billStageIndex`/`stageTimeline`, using the shared `.gb-timeline` component; its
**current** node — the bill's latest recorded stage — pulses via `@keyframes gb-node-pulse` (a
clearly visible grow, `transform: scale` up to 1.28 so it doesn't reflow the label, plus an
expanding gold halo), off under `prefers-reduced-motion`, so the eye lands on where the bill is now).
**Opening a bill makes the URL a shareable deep link**: `openDetails` pushes `#bill=<billKey>` (via
`history.pushState`, a `modalPushed` flag guarding it — no push when the modal was opened *from* a
`#bill=` link, and a `replaceState` swap when jumping straight from one bill to another so history
doesn't stack), so the address bar / "Share this bill" link is always copyable and bookmarkable, and
**browser Back closes the modal** (a `popstate` listener). `closeDetails(fromPop)` pops that entry
(Back == close) or strips a deep-link hash it didn't push, and cleans up only when the close didn't
come from the pop; the ✕ handler calls `closeDetails()` with no argument so the click event isn't
mistaken for `fromPop`.
The original Illinois Elections page (now archived as `illinois-elections-v1.html`, linked from the homepage's "Our story" timeline) was reframed **ballot-first**: a Capitol hero — `#hero-flag` (populated by
`renderElectionHero`) shows `assets/il-capitol-building.png`, the **Illinois State Capitol** as gold
line-art (keyed to a transparent background so it drops onto the dark hero in both themes), with a
separate **waving Illinois flag** SVG (`.cap-flag`/`.ilwave`, a CSS `@keyframes capflag`, off under
`prefers-reduced-motion`) overlaid on the building's flagpole so the flag animates. This replaced the
earlier flag-on-a-pole SVG and its JS ripple; the old mouse-following "flag cursor" flourish is also
gone. Copy: "Illinois Elections" / "Know who's on
your ballot before you vote." / a dynamic "Next election" line (the earlier "Explore races" CTA
button was removed)). The **"Important Dates" panel and its two ballot cards were removed** (per
request — the election calendar below already shows both ballots, with their dates and timelines);
`renderElectionHero` now only draws the Capitol hero and the "Next election" line. All races are shown by
default — `init()` calls `revealAllSections()` unconditionally at the end of load, so the bottom
"Browse by office" grid shows on **every** load including a first-time direct visit with no `#race=`
deep link and no saved view, not only when a deep link or the map/finder reveals sections); the
earlier "click a ballot to filter" behaviour was removed. The rich race engine (groups, five drawers, calendar,
Springfield, picker) is unchanged. The office-card area's **stat scorecards (`#tiles` /
`renderTiles`) and the ballot-date / "Only races with candidates" / Clear / "Follow every race"
controls were removed** — the `#filters` bar now holds **only the search box** (`#f-search`,
placeholder "Search races & candidates…", widened to fill its row so the placeholder isn't
clipped). Search is now the only race filter (`state.filters = { search }`; the old ballot-date /
has-candidates / ward filters and their code were deleted); `#rss-pop`/`openRss` stay for the per-race
and Springfield feeds, and the empty-state "Clear filters" button calls `clearFilters()`. **The standalone Illinois county finder (`#bfinder`,
`renderBallotFinder`) was removed** — the Explore Chicago map below (retitled "Find your ballot")
is the single ballot entry now, so the redundant second IL map + county/ward picker are gone, and its
code and CSS (`renderBallotFinder`, `resolveBallot`, `cmOpenWardBallot`, the `.bf-*` rules) were deleted. What that finder
used to be (kept here for context): a **"Find your ballot"** map-first
entry (`#bfinder`, `renderBallotFinder`): a geographic **Illinois county choropleth** — all 102
county paths + the state outline from the committed `assets/il-counties.json` (generated from US
Census county geometry, equirectangular north-up with a cos(lat) correction; fetched fail-soft, so
the whole finder stays hidden if it doesn't load), rendered on the same dark viewport as
legislation's map with gold county borders, **Cook County (Chicago) highlighted and gently pulsing** (`.bf-cty.is-cook`, marking the covered area),
a gold glow outline, and the selected county pulsing (`.bf-cty.is-sel`). The map SVG is sized with
`height: 100%`, so `.bf-viewport` must carry a **definite `height`** (not just `min-height`) — a
percentage height resolves to 0 in WebKit/iOS Safari when the flex-item parent's height is
indefinite, which rendered the whole map as a **black square on mobile**; the viewport is 300px
(260px under 760px) — deliberately kept small since the detailed Chicago exploration lives in the
separate **Explore Chicago** map below. (Legislation's US map avoids the same bug via `aspect-ratio`
on `.ee-mapwrap`.) A **place picker** beside it (Chicago /
Elsewhere-in-Illinois chips + a Chicago **ward** `<select>`) and clicking a county both resolve a voter to their ballot
(`resolveBallot`): Chicago → the city groups (citywide, council, cps_board,
police_district_council) **plus** the statewide/federal groups, with the 50-ward Alderperson list
narrowed to the chosen ward via a new `state.filters.ward` (matches `r.district === "Ward "+N`, only
on the `council` group); any other county → statewide + federal only, with a note that local races
for that county aren't tracked yet. The **coverage scope** is stated in the hero as an `.el-cov` line ("**Live now:** local races for
Chicago & Cook County, plus every Illinois statewide & federal race. Local races for the rest of
Illinois are coming soon." — only "Live now:" bold); **Cook County pulses** on the map to mark the
covered area, and the "Elsewhere in Illinois" chip sets a matching "coming soon" status. (The earlier
inline `.bf-coverage` note, the map legend, and the corner "click a county" hint were removed to keep
the finder clean.) It drives the same `state.view` Set + `applyView()` the picker
uses (so the sections reveal and the page scrolls to `#groups`), and `#f-clear` also drops the ward
and the finder's selection. The lookup is **map + picker only** (no address/ZIP geocoding) so it is
fully offline and deterministic. The page's ballot entry is the **"Find your ballot"** section
(`#chimap`, `renderChicagoMap`, titled "Find your ballot" / "Pick where you live and we'll show
every race you can vote in."): a **colorful, zoomable geographic choropleth of Chicago** with a
**Wards (50) / Neighborhoods (77) toggle** (`cm-seg`). The detail card (`.cm-detail`) is a **fixed
height matching the map (560px; auto/stacked under 820px) and scrolls internally** so a long ballot
list doesn't unbalance the row (`.cm-body` is `align-items: start`). A small **Illinois locator inset** (`.cm-locator`,
`cmBuildLocator` — the `state_d` outline + Cook County from `il-counties.json`, a gold Chicago dot at
Cook's centroid) sits to the left with **two dashed callout lines** (`.cm-connect`, `cmDrawConnector`)
fanning from the Chicago dot to the big map's corners — the classic magnifier/"you-are-here" device;
it's anchored to element rects (redrawn on resize) and hidden under 820px (the finder already shows
Illinois on phones). Geometry is the committed `assets/chicago-map.json`, generated
by **`scripts/build_chicago_map.py`** — it fetches the two authoritative boundary sets from the City
of Chicago open-data portal (the 50 City Council **wards**, dataset `p293-wvbd`, and the 77
**community areas**/neighborhoods, dataset `igwz-8jzy`), projects BOTH into one shared SVG space (so
ward and neighborhood polygons overlay exactly), Douglas-Peucker-simplifies each ring, and — crucially
— computes the **neighborhood↔ward correspondence by spatially sampling a dense grid** (each point's
community area and ward found by point-in-polygon, co-occurrence tallied), so every area carries its
ranked overlapping wards and vice-versa (validated: Loop→42, Lincoln Park→43/32/2, Lakeview→44/32/47/46,
Hyde Park→5/4, O'Hare→41). Pure stdlib (no geo deps), `--self-test` for the geometry helpers; fail-soft
(a portal outage leaves the committed asset in place). The map has **zoom + pan** (± / reset buttons,
wheel-zoom about the cursor, drag-to-pan with clamping, a `cmDidDrag` flag so a drag isn't a click; the
zoom buttons / `.cm-zpct` / `.cm-hint` carry **fixed light colors**, not theme tokens, since they sit on
the always-dark map viewport and would otherwise go dark-on-dark and vanish in light mode) and
each region is a `.cm-reg` filled from a vivid `CM_PALETTE`; the selected region has a **large, high-contrast pulse** (`@keyframes cm-pulse` grows the gold outline 2.5→6.5px and the glow to 26px) as a low-vision aid. The
`.cm-mapwrap` carries a **definite height** (560px; 440px under 820px) so the `svg{height:100%}` isn't
the WebKit black-square bug. Clicking a region fills a **detail card** (`.cm-detail`, styled like
legislation's `.ee-detail`): a **ward** shows "Ward N", the neighborhoods it covers, then the **actual races on that ballot as
expandable rectangle bars** (`cmRaceItem`): the ward's Alderperson race (`cmWardRace`, `r.district ===
"Ward "+N`) plus every race that's the same for all Chicago voters (`cmCommonRaces` — citywide offices,
CPS Board President, the Illinois statewide `il_exec` offices and the U.S. Senate seat), **grouped into one
bucket per election date** (`cmAppendBuckets`: "Nov 3, 2026 races", "Feb 23, 2027 races", soonest first,
each with a count — `.cm-bucket-h`). Clicking a bar
expands it in place to the full details (`cmRaceDetails` — each candidate with party, petition status,
money and an official-source link), and a single boxed `cmDistrictNote` (`.cm-more`) warns
**"⚠️ Address-specific races — CPS subdistrict, police district council, Illinois Senate & House, and
U.S. House. Open the other ballots below to see them."** (the earlier "See Ward N's full ballot →"
button and its `cmOpenWardBallot` were removed); a
**neighborhood** shows its name (`cmNiceName`
title-cases, fixes O'Hare/Lakeview/McKinley Park), how many wards it spans, the same expandable common-race bars, and **tappable ward chips** (→ switch to ward view, select +
`cmFocusRegion` zooms to it, since the alderperson varies by ward). Below Explore Chicago sits a
**2026 federal-midterm notice**
(`#midterm-banner`, "The 2026 midterms decide control of Congress") — shown only when the federal
races are present. It is **information only** (a plain `<div>`, per request — it used to be a button
that revealed the federal sections, with a "See the federal races →" call to action; both were removed).
The hero's "Chicago & Illinois · 2026–2027" overline (`.el-overline`) is full-contrast text, and the
race-card pills — party (`.party-pill`), candidate status (`.pchip`, e.g. "On ballot") and the ballot-date
badge (`.badge.ballot`) — share one readable style: full-contrast text, a 1.5px border in the pill's colour
(`--pc`) and a light tint of it; the "Timeline" and "Potential candidates" toggles are full-contrast too.
The default view was **decluttered** (it had too many overlapping entry points): the finder's
duplicate "Coming up" list, the **"Build your view" section-picker UI** (`#picker` / `#picker-empty`
— the `state.view` / `applyView` machinery and its `picker-all` button stay in the DOM, hidden, so
`revealAllSections()` and the ballot cards still reveal the right sections) and the big "Two big
ballots ahead" intro paragraph were all removed, leaving a clean stack: Hero → **Find your ballot**
(map + place picker, vertically centered) → midterm callout → the revealed races → the sources
cabinet (now collapsed). The **election calendar**
(`#calendar`) is now **always shown** (each card's **"Election Day · <date>"** is a full-contrast pill tinted
with the card's accent, `.cal-card .cal-when` — the old 13px accent-coloured text was unreadable; ungated — visible whenever `#cal-grid` has cards; **no
"≈ expected" tags** on any timeline date — removed per request; the calendar legend just says to confirm
exact days with the official source; the RSS feeds dropped their "(expected)" / "~" markers too) with the
**current/next timeline milestone pulsing** (`.tl-item.next .tl-dot` → `@keyframes tl-pulse`, a **big** scale-1.32 + wide-ring pulse for low-vision readers).
The standalone **"Recent Illinois legislative activity"** section was **removed and merged into the
Springfield "rules of the game" section** (see below): the general recent-activity feed now rides that
section's **"Other"** tab. `loadIlRecent()` still fetches the legislation `data.json` fail-soft
(`state==="il"`, newest recorded action first) to populate `state.ilBills` + the shared
`state.ilTagColor`, but instead of its own section it feeds the "Other" tab and re-renders Springfield.
The **"Explore entire catalog of IL bills ↗"** button (`#ilr-explore`, `legislation.html#state=il` in a
new tab, via the `#state=<code>` deep link → `eeApplyFilter`) was relocated to the bottom of the
Springfield section.
**Hearings & Public Comment is its own site** (Nov 2026): [Govbot Public Hearings](https://publichearings.getgovbot.org/), repo
`frankies2727/govbot-public-hearings` (page, scraper, feeds, schemas and their history moved there; its CLAUDE.md holds the page and
scraper notes that used to live here). It scrapes every 12 hours (07:17 and 19:17 UTC, just before this site's scheduled deploys) and Vercel deploys it in about a minute.
Here, `dashboard/hearings.html` is a forwarder that keeps the hash (`#hg-<code>`), the header/drawer/footer
and the homepage slide link the new site, and deploy-docs.yml's "Copy hearings data and feeds from Govbot
Public Hearings" step (every deploy, fast path too, fail-soft) clones that repo and copies `hearings.json`,
`hearings.xml` and `hearings/*.xml` into `docs/src/dashboard/`, so old feed addresses keep updating and the
homepage slide, search, legislation and the elections step's Springfield cross-reference keep reading
`hearings.json`. Its page loads `govbot.css` / `govbot-shell.js` / `govbot-utils.js` / `flags/` from this
site by full address and copies the shell templates daily, so keep those paths stable.
`architecture.html` is retitled **"How Govbot Works"** and now opens with a nontechnical layer: a
plain-English six-stage overview pipeline (`.gw-pipeline`: Government sources → Govbot pipelines →
Validate + normalize → AI topic tagging → Open data → Your dashboards) and a "How it stays
trustworthy" card strip (`.gw-trust`: twice-daily refresh, source lineage, fail-soft, open RSS,
open source, known limits), with the existing detailed per-pipeline diagrams kept below as the
"full picture" (progressive disclosure). Stale product labels were updated to the new names.
All six pages (including `search.html`) share a single **browser-tab favicon**: an inline SVG data-URI of a **gold gavel**
(flared drum head with a gold center band, a turned handle, and a sound block) on the dark rounded
civic tile, crisp at 16px — replacing the earlier robot-face and per-page torch/pinwheel icons.

**Site structure (Dec 2026) — this supersedes the older landing/nav/about.md/desktop.html notes below where they differ.**
Top-level nav: **Download · Catalog · How It Works · Made With Govbot ▾ · About · GitHub Repo ↗** (the Data ▾ menu was removed in Dec 2026: its items live on the Download page — `#data`, `#cli`, `#ai` — and the footer's Data column) (templates `docs/theme/header.html` /
`footer.html`, synced by `sync_shell.py`; the Data menu's "Clone the datasets" → `download/#cli`, "Read it from an AI" →
`download/#ai`). Pages are mdbook markdown whose body is one `<div class="gb-landing" data-up="../">` block (same rules
as `readme.md`: each `<section>` one unindented block, no blank lines, `gl-mono` not `<code>`), so they inherit the shell,
the `.gl-*` CSS and `landing.js`; `data-up` is the relative path back to the site root (landing.js prefixes it onto
`dashboard/…` fetches and avatars; every behaviour no-ops when its element is absent):
- **Hero spacing** (Dec 2026): every top hero ends with one shared bottom padding, `--gb-hero-pb` in `govbot.css` (72px, 48px at 760px), used by `.gl-pagehead` and `.gl-home-hero`; a page hero with a picture adds `has-art` to its `.gl-wrap` and a last child `.gl-ph-art` (a drawing; text left, picture right, below on phones). About = Chicago-cap robot, How It Works = Uncle Sam robot, Made With = beanie robot, Download = Chicago-cap robot (the Desktop screenshot is in the section below; both theme images load, as the toggle can switch them: do not make the first-screen ones `loading="lazy"`, it doubles LCP).
- **Home** (`docs/src/readme.md`): opens with the Govbot Desktop download block (the same `.cl-hero` markup as Download, `.gl-home-hero`) titled **"Audit Your Government"** as the page h1, with three numbered points (`.gl-paths`: get Govbot Desktop, audit your elected officials, connect your AI tool) (its "Download / Get Started" button links to the Download page; no OS picking on Home) — the Liberty hero, its embers script and `liberty-hero.webp` were removed (Dec 2026; the paragraphs below that describe Liberty are history) — then a four-cell strip (`.gl-proof`: 56 Jurisdictions · Decentralized · Built By Humans · Ethical AI; words use `.gl-num.is-word`), "Possibilities with Govbot" (`#possibilities`, three `.gl-pcard`s: audit your politicians with a copyable Claude prompt, track issues via the social media trackers, build civic websites) Keeps the site/org/dataset JSON-LD (the firehose finale moved to How it works).
- **Download** (`docs/src/download/index.md`): Govbot Desktop on top (ported from the retired `dashboard/desktop.html`; styles are `.gl-dl .cl-*` in `mdbook-civic.css`, the OS picker and "Things to ask" copy chips live in `landing.js`), then `#cli` (install, basic commands, DuckDB), `#build` (Build your own) and `#ai` (the llms.txt prompt).
- **Catalog** (`docs/src/catalog/index.md`, Dec 2026): every legislative session Govbot holds from 2025 on, per state, with what is missing or incomplete and why. **Generated** from Govbot's session list (the generator isn't in this repo); don't edit `index.md` by hand, change the generator. The head's intro paragraph and the "Rules we build by" list (#583) must be in the generator's template too, or the weekly refresh drops them: `scripts/test_catalog_page.py` fails the refresh PR if they are missing (`.cat-rules-h` and `.cat-rules` in the CSS replace the inline styles). Layout: the page head (intro, "As of" line, "What we can't check" note), "At a glance" (`#overview`: one `.cat-tile` per state linking to its section, one marker per session; a green edge marks a state with an `active` session), Recent changes (`#recent`: the newest 8, the rest behind "Show N more"), States (`#states`: one `<details class="cat-state">` per state, its heading `h3#<state>` inside the summary; sections with an active session start open; a small inline script opens a section when a link or hash points into it) and `#glossary`. One marker per session status (shape + colour, `.cat-mk-<status>`), always next to its word in tables. Styles: the "Catalog page" block (`.cat-*`) at the end of `mdbook-civic.css`; on phones each session row becomes a small card. The design leads with what is available (active, adjourned, archived) while every gap stays stated in full. **Anything that is not the generator's goes on a hand-written page**, e.g. `docs/src/catalog/more.md` ("More than legislatures": Chicago, executive orders, campaign money; linked from the footer): the generator rewrites `index.md` in full, so edits there are lost.
- **Made With Govbot** (`docs/src/made-with/index.md`): the projects carousel (live Legislation / Hearings / Elections cards, the Social media trackers feed, "Your project") plus a plain grid of every project (`.gl-pgrid`).
- **How It Works** (`docs/src/how-it-works/index.md`, Dec 2026): the firehose canvas animation (`#stream`, moved from Home) and the six-stage pipeline + trust cards (`#pipeline`, moved from About; from `architecture.html`, which stays as the out-of-nav deep dive). About's old `#how` forwards here.
- **About** (`docs/src/about/index.md`): `#why`, `#history` (2022–2026 timeline; 2025 links the deck `2025_deck.md`), `#contribute` (the contributor-cursor band + contribute cards) and `#faq`. `scripts/build_sitemap.py` builds the FAQPage JSON-LD from this page's `.gl-faq` (`FAQ_PAGE`).
- **Theme (Dec 2026): light by default.** The header's theme button opens a small menu (`.gb-theme` / `.gb-theme-menu`, `menuitemradio`s): Light, Dark, Match system. `localStorage['govbot-theme']` holds `light`, `dark` or `system` (nothing = the page's default: light, or dark where `<html data-gb-default-theme="dark">` says so, as on the sites built on Govbot: Explore Bills, Public Hearings, the social media dashboard). The choice is also kept in memory, so the menu still switches when storage is blocked. A page whose header has no theme control (Know Your Ballot, which draws its own switch) is left alone. Every page's pre-paint `<head>` snippet (`docs/theme/head.hbs` and the inline copies in `legislation.html`, `architecture.html`, `search.html`, `illinois-elections-v1.html`) always sets `data-theme` to `light` or `dark`; `govbot-shell.js` re-applies it and follows the device while Match system is picked. The base CSS tokens are still the dark palette with `[data-theme="light"]` overrides, so a page without the snippet falls back to the OS. A bare `[data-gb-theme-toggle]` with no menu around it (an older header copy on a sister site) still flips light/dark.
- `dashboard/desktop.html` and `claude.html` are hash-keeping redirects to `../download/`. The old `about.md`, `dashboard-guide.md`, `state-status-reference.md` and `2025-Decentralize/` are deleted; `[output.html.redirect]` in `docs/book.toml` keeps their addresses working. History = 2022, 2023, 2024 pages + the 2025 deck.

**The site root is the civic landing (the main homepage), not a dashboard page.** The whole site —
the mdbook text docs *and* the dashboards — now wears one civic shell. The root
`https://getgovbot.org/` is rendered by **mdbook** from `docs/src/readme.md`, the
civic landing (`.gb-landing`, designed on the "Govbot Landing Revamp" Design canvas). Top to bottom:
a hero with the big green **Liberty** (`dashboard/assets/liberty-hero.webp`, a soft green glow behind her
in dark mode, a deep-green rounded "night" panel in light mode so she stays prominent; the square sparks once baked into the PNG were erased and replaced by live **rising embers** — a `.gl-embers` canvas in `landing.js`, positioned in the image's own 520×1000 pixel space, flickering up off the torch and past the crown, a still scatter under reduced motion; the "Open civic data · Government Transparency" overline has a rule on **both** sides; **on phones (≤620px) she stands inside the hero beside the headline**, not stacked below it — absolutely positioned full-height on the right with a left-edge fade, the copy at 62% width over her with a text-shadow, the overline on its own full-width line above her torch, and in light mode the phone hero becomes the same deep-green night panel (dark-token overrides on `.gl-hero`); tablets (621–860px) keep narrower side-by-side columns); a **"By the numbers"** strip
(56 jurisdictions · < 1 min to clone · $0 to tag · 2×/day refresh); a **"Built together" band** (`.gl-crew`, designed on the "Govbot Contributors Opener" Design canvas) right above Projects — the copy "Govbot is built by people who believe government information should be open to everyone." (one subheadline-size block, full-contrast) + an "18 contributors · Meet them ↗" button (→ the GitHub contributors graph), over a dotted workspace of real Govbot pieces (a terminal of real `govbot` commands, a `govbot.yml` excerpt, the merged PR #192 card, `hearings.xml`), with the project's **contributors as live multiplayer cursors** (`landing.js`: coloured arrow + avatar + `@handle` label, a soft-spring glide between spots that never park on — or glide across — the copy, an occasional click ring; half of them on screen at once — 9 desktop / 4 phone — handing over as they pause so all 18 pass through; cursors keep their name tags clear of each other (`crowded()` steers each new resting spot away from other cursors' positions/targets, a gentle vertical separation nudge pushes overlapping tags apart, and `@sartaj` — `.is-lead` — always draws on top); the name tag and chat bubble are `width: max-content` because they sit inside a 22px cursor box — without it Safari shrink-wrapped the tag and clipped names ("@sart"); `@sartaj` is always on screen and, every so often when he pauses, types **"government data as Git"** letter by letter in a Figma-style cursor-chat bubble (`.gl-cur-chat`, held a moment then cleared; shown whole under reduced motion); between wanders the cursors **do real work in the workspace**, one task of each kind at a time — **type a real `govbot` command** into the terminal's live prompt (it then joins the 5-line history), **rewrite the `govbot.yml` topic** (backspace + retype the key and two description lines, excerpts of the real `scripts/govbot-dashboard.yml` descriptions, the edited span tinted in the editor's colour), **stick a note** (`.gl-crew-note`, a short to-do signed "— @handle", fades after ~7s, ≤2 at once) or **drag a selection box** (`.gl-crew-marq`) — notes/boxes only where `freeSpot` finds open canvas clear of the copy and every window (so phones, with no free canvas, skip them); rAF gated by IntersectionObserver + tab visibility, a still scatter under reduced motion). The contributor list (people only, bots left out) is hard-coded in `landing.js` with avatars vendored in `dashboard/assets/contributors/` — refresh both as people join. Below 1180px the copy sits on top and the two code windows go below it (PR/RSS cards hidden); **"Projects built on Govbot"**, a
**carousel** (a CSS `scroll-snap` row so swipe/scroll work without JS; prev/next + named tab chips +
"n / 5" counter driven by `landing.js`; the row's height **follows the active slide** (`fitHeight` → `--car-h`, re-fit by a ResizeObserver as live cards load) so a short slide leaves no empty band, peeking neighbours are capped to that height with a bottom fade, and the chip row auto-centres the active chip with edge fades) of five slides — Legislation (live **recent activity**, one bill
per state up to 4, with the **sponsor avatar chips**: vendored headshot over a party-tinted initials
monogram, first 3 then "+N more", non-person sponsors skipped), Hearings (live calendar-figure rows),
Illinois elections (next ballot date + countdown + what's on it + the ballot after, from
`elections.json`), **Social media trackers** (the chip / slide label — formerly "Social bots"; the header's
"All projects" blurb says "Social media trackers & build your own" too; "Track legislation wherever you scroll.": the 13 topics, four green platform buttons — Bluesky → `@govboteducation.bsky.social`, Twitter (X logo), Threads, Instagram — and a **live auto-scrolling feed of the bots' real posts**, designed on the "Govbot Bots Feed" Design canvas: `landing.js` fetches, fail-soft and only once the carousel nears the screen, the bot repo's own dashboard data `socialmediatracker.getgovbot.org/data.json` (its `feed`: exact post text + URL + `posted_at` for Twitter/Threads/Instagram, the chip from the record's `date` + `action`) and Bluesky's public AppView API (`getAuthorFeed` for the 13 topic accounts; each shown post's dated action line is read from the bot's own reply via `getPostThread` — none → no chip, never guessed); the newest 5 per platform are interleaved (20 posts), each showing "Posted: <date>" (Central time), with its coloured text (posted date, action chip, topic, "View post ↗") and border **alternating green / gold post by post** (`--pf`: brand green, or `.is-gold` → the landing-only true-gold `--gl-fgold`, since the brand `--gb-gold` is green; `postHtml(p, clone, n)` sets it from the post's place in the whole scrolling run, so the looping copy keeps alternating), the list rendered twice so the rAF scroll wraps (copy `aria-hidden`, untabbable), paused on hover/focus/touch and while the slide isn't active, static under reduced motion), and a dashed
"Your project" slide; **"Build your own"** (install / run / clone steps with copy buttons + the
"ask an AI" `llms.txt` prompt; the landing's outline buttons (`.gl-btn-ghost` — "Get the data", "How Govbot
works", "Contribute on GitHub", the build links, and the closing "Explore the projects", which is now an
outline button rather than a filled one) carry a **2px full-contrast border** so they clearly read as buttons); **"Our story"** timeline (2022→2026, linking the History pages; the current 2026 point pulses big — a growing glow core plus an expanding ring; then a dashed line runs to a hollow **"Next · On the roadmap"** node: four linked cards distilled from the open GitHub issues — MCP/ChatGPT-Claude #25, easier installs #19, more of government #28, fresher data #111 — plus a "Pick a good first issue ↗" link led by a GitHub mark in the same green outline chip as the footer social icons (`.gl-gh`); refresh them as issues close) +
**Questions** FAQ; and the **"From the firehose to the point."** canvas animation as the finale, its heading followed by `.gl-finale-sub`: "Govbot is an open-source infrastructure and data system that turns U.S. government legislative activity into structured, version-controlled, AI-processable data that anyone can build on." (its old "Democracy happens every day…" overline moved up into the "Built together" band as new copy). The
behaviour lives in **`docs/theme/landing.js`** (`book.toml` `additional-js`; a no-op on every page
without `.gb-landing`). Its live cards and the firehose canvas are **ported verbatim from the retired
dashboard homepage** — only the fetch/link paths gained a `dashboard/` prefix (including the
`legislator_images.json` photo paths) — and the old made-up placeholder rows were replaced by the shared
`.gb-loading` / `.gb-state` (error + recovery link) components. It also **swallows ←/→ on the landing**
(capture phase) because mdbook's `book.js` maps them to previous/next chapter; inside the carousel
they move between slides (doc pages keep chapter navigation). The landing uses `<span class="gl-mono">`
/ `.gl-code-t`, never `<code>`, because `book.js` runs highlight.js over every `<code>` element; and
mdbook wraps every `<h1>`–`<h3>` (raw HTML too) in an `a.header` anchor, which the landing CSS
neutralises. mdbook's `.content a:link` colour out-ranks plain class rules, so the landing pins its
button/card/timeline link colours with `!important`. The full project reference (install, commands,
DuckDB, data catalogs, contributing, history, FAQ) is now split across the Download and About pages (see "Site structure" above); `README.md` is kept in step with them. mdbook wears the civic skin via a custom theme in **`docs/theme/`**:
`index.hbs` injects the shared `.gb-header`/`.gb-drawer`/`.gb-footer` (all nav/asset hrefs prefixed
`{{ path_to_root }}`, pointing into `dashboard/…`; brand → `{{ path_to_root }}` = the landing) and
loads `dashboard/assets/govbot.css` + `govbot-shell.js`; `head.hbs` is the pre-paint
`localStorage['govbot-theme']` snippet; `mdbook-civic.css` (via `book.toml` `additional-css`) maps
mdbook's own CSS vars onto the civic tokens (`!important`, beating mdbook's `html.rust`/`html.coal`
theme classes), offsets the sticky header, hides mdbook's 3-way theme picker (the civic
`[data-gb-theme-toggle]` drives theme), and holds the `.gl-*` landing styles (plus the ported
`.activity-row`/`.ar-*`/`.mini-date`/`.stream-*` rules, scoped to the landing) +
`body:has(.gb-landing)` full-bleed rules (sidebar/menu-bar hidden on the landing only). The landing
HTML in `readme.md` keeps **each `<section>` as one unindented block with no internal blank lines** —
CommonMark ends an HTML block at a blank line and would render the next indented lines as a code
block. The **old dashboard homepage `docs/src/dashboard/index.html` is retired to a tiny redirect to
`../`** (the root landing, preserving any hash), so there's one homepage; the five dashboard pages'
brand/home link now points to `../` and their "Govbot docs ↗" footer/hero links to `../about/`.
Because this touched `docs/theme/**` + `docs/book.toml` (neither `dashboard/**` nor `*.md`), the
migration merge ran one full ~40-min build; later landing/doc tweaks (only `*.md` or `dashboard/**`)
stay on the fast path. The shell/search/nav details below still describe the dashboards.

The Pages site has a **civic landing homepage (mdbook root) plus three dashboards plus a
How-Govbot-Works page plus a global search page**:
`docs/src/readme.md` → the site root (the **civic landing / Homepage**),
`docs/src/dashboard/index.html` (**redirect** → `../`, the old dashboard homepage retired),
`docs/src/dashboard/legislation.html` (**forwarder** → Govbot Explore Bills, its own site since Dec 2026;
it keeps `#bill=` / `#state=` / `#q=` hashes),
`docs/src/dashboard/hearings.html` (**forwarder** → Govbot Public Hearings, its own site),
`docs/src/dashboard/michigan-elections.html`, `minnesota-elections.html` and `wisconsin-elections.html`
(**Michigan / Minnesota / Wisconsin Elections**: each forwards to its Know Your Ballot guide,
https://knowyourballot.getgovbot.org/<state>) and
`docs/src/dashboard/illinois-elections.html` (**Illinois Elections**: forwards to
Know Your Ballot: Illinois, https://knowyourballot.getgovbot.org/illinois,
a Frankie Labs project built on Govbot's elections data; the homepage's "Find your ballot" links there
directly. **Naming for more states:** `<state>-elections.html` (full lowercase state name), archived
versions `<state>-elections-v<N>.html`; `elections.html` forwards to `illinois-elections.html` and becomes
a state picker once there's a second state. Data/RSS files keep their names (`elections.json`,
`elections.xml`, `elections/*.xml`) since feeds and the archived page read them; a new state's are
`<state>-elections.json` / `.xml`. Every forwarder keeps the hash, so `#race=<id>` links still land),
`docs/src/dashboard/architecture.html` (**How Govbot Works** — a static, no-data explainer of all
three backend pipelines), and
`docs/src/dashboard/search.html` (**Search** — the site-wide search page).

**Govbot Desktop (now the top of `download/index.md`; `dashboard/desktop.html` only redirects).** The download page for the `apps/desktop` app (Data / Connect
Claude / Contribute your computer): one big button that picks the visitor's OS in a few lines of JS (default Mac
Apple Silicon), plain links to the other builds, all pointing at `https://github.com/chihacknight/govbot/releases/latest/download/<asset>`
(`Govbot-mac-arm64.dmg`, `Govbot-windows-x64-setup.exe`, `Govbot-linux-x64.AppImage`/`.deb`; Apple Silicon Macs only, since CI can't test an Intel build; Windows visitors get the Windows installer (unsigned, so a SmartScreen tip),
published by the automatic `desktop-v<version>` release every merge that changes the app creates, the patch number counting up from `tauri.conf.json`'s MAJOR.MINOR), with first-open tips per OS. It reuses the real Claude screenshots in
`dashboard/assets/claude/` (retake when Claude's UI changes). `dashboard/claude.html`
is only a redirect (hash kept) to it, so old links work. The homepage links it from the `#desktop` band (above
"Built together"), the Projects menu and the footer. The retired `.mcpb` extension (`actions/mcp` bundle) is no longer promoted on the site. Its hero shows the app in a Mac window (`assets/desktop/app-mac-light.webp` / `-dark.webp`, swapped by the site theme like the rest of the page); the cited Claude answer sits under "Connect Claude".

**Global search is cross-site.** (Dec 2026: the header no longer links it — the drawer's search box, the top bar's search icon and their `govbot-shell.js` handler were removed because search is moving to its own site; `search.html` stays reachable from old links and `legislation.html#q=` until then.) It used to be reached from the mobile drawer's box and the top bar's icon, routing to `search.html#q=<query>`. `search.html`
shares the standard shell and, on load or `#q=`/`?q=` change, fetches `data.json`, `elections.json`,
`hearings.json` and `people.json` (all fail-soft) and searches them in-browser, rendering **five
categorized result groups** — **Bills** (id/title/sponsors/tags → `legislation.html#bill=<key>`),
**Legislators & sponsors** (the whole `people.json` roster, name/party/area, party-coloured →
`legislation.html#q=<name>`, which filters bills by that sponsor), **Election candidates** (official
+ potential, each tagged → the race, see below; each card says **which race and when** — "Running for
<office> — <district | Statewide (all of Illinois) | Citywide (all of Chicago)>" and "On the <date> ballot ·
<stage> election", `raceArea` / `raceWhen`), **Races & offices** (office/district/ballot →
the race), and **Hearings** (title/committee/bill → Govbot Public Hearings `#hg-<code>`). Each group shows a
count, caps the list at 60 with a "refine" note, and there is a live result total. **Jump chips** are
coloured `<button>`s (category icon + label + a filled count badge, in the section's colour) that
`scrollIntoView` the section — they used to be `#cat-…` links, and since the hash carries the query a
click cleared the search (the `hashchange` handler now also ignores hashes without `q=`). **Bills** get a
**jurisdiction filter** (`jurisFilter`: "All" + one flagged chip per state with matching bills, by count;
one pick at a time, reset when the query changes; the head shows "N of M"). **Result cards** show the
jurisdiction's flag + name, the bill/doc id chip and a type badge on top, then the title (3-line clamp),
then sponsors/details and topic chips (`resultCard`; flags via `flagSrc`, the elections file's
`illinois`/`chicago`/`cps` → `il`, `usa` → `us`). Jurisdiction names: the bill index's names win over the
elections file's ("usa" there is "United States (Illinois seats)"), and federal is always "USA (Federal)".
The page is `search.html` is authored by assembling the shared shell (favicon, header, drawer,
footer) with the page's own hero + `#s-results`; input is debounced and mirrored into the hash.
Candidate/race results deep-link as **`illinois-elections.html#race=<id>`** (or `#office=<group>`), which
Know Your Ballot: Illinois maps from Govbot's race ids to its own races. The archived v1 page tags each race card with `data-race-id`, and `applyElectionsDeepLink()` reveals every
section, then `alignDeepRace()` (called at the end of every `render()`, so late maps/incumbent
fetches don't lose the place) scrolls to and briefly flashes (`.race-flash`) that race.

**Every page now wears the same shell as the Homepage** — the old
per-page tab bar + brandbar (logo + 3-button light/auto/dark theme pill) have been **retired**.
All six pages (the five flagships plus the utility `search.html`) share, byte-for-byte, the global-nav header (`.gb-header`: the `assets/govbot/govbot-body.webp`
mascot logo (the full-body Chicago-star cap robot from Erin Grumieaux's hand-drawing, one transparent drawing for both themes, 54x64 in the 80px header; the square head crop `govbot-head-32.png` is only the favicon, since a full body is illegible at 32px; the touch icon `govbot-touch-180.png` is the full body on white (iOS paints transparency black); the
old AI-drawn Capitol robot `govbot-mark.*` is gone everywhere) linking to the Homepage — enlarged to 64px tall with a 28px "Govbot" wordmark that is **Chicago sky blue
(`--gb-primary-hi`, via `--gb-brand-word`) in dark mode** and the normal text colour in light mode, the Projects / Data mega-menus + How Govbot Works /
**GitHub Repo** plain links (the "GitHub Repo ↗" link → the repo, in a new tab; formerly labelled
"About"), a search icon (`.gb-search-btn` → search.html; no search box in the top bar), and a single `[data-gb-theme-toggle]` icon button), the
mobile `.gb-drawer` (hamburger → search + the **same nav as desktop**: collapsible "Projects" / "Data"
`<details class="gb-dgroup">` groups holding the same items as the desktop dropdowns — icons + descriptions —
then How Govbot Works / GitHub Repo ↗; no separate "Home" link, the logo goes home; a tap on any link,
including the spans inside a group item, closes the drawer), the civic `.gb-footer` — **the header, mobile drawer and footer are each one template for the whole site**: `docs/theme/header.html` (header + drawer) and `docs/theme/footer.html` are the single sources, written into `docs/theme/index.hbs` (homepage + doc pages) and every `docs/src/dashboard/*.html` page by `python3 docs/theme/sync_shell.py` (`--check` reports drift); edit the templates, never a page copy. Placeholders: `{ROOT}` site-root folder, `{HOME}` the homepage (`index.html` on mdbook pages, whose `path_to_root` is empty at the top level), `{DASH}` the dashboard folder. The current page's nav/drawer link gets `aria-current` at runtime in `govbot-shell.js` (a same-site path match), not in the markup; search forms carry `action="{DASH}search.html"` so they work from any page. **Header nav:** **Projects ▾** (only things built on Govbot: Legislation, Hearings & Public Comment, **Know Your Ballot ↗** (one item, "Every race, candidate, judge & question on your ballot, by address", with its elections as small pills under it, `.mega-states`, in two groups: **Upcoming** (Chicago · Feb 23, Jacksonville · Mar 9, Denver · Apr 6, Oak Park · Apr 6, River Forest · Apr 6, Wisconsin spring · Apr 6) and **Past · Nov 2026 midterms** (Illinois, Michigan, Minnesota, Wisconsin), each label with a coloured underline — green upcoming, blue past (`.mega-states-h.is-up` / `.is-past`, `.gb-when` in the footer); the footer's Explore column lists them the same way, `.gb-footer-sub`; add a new guide in all three places) + **Social Media Trackers Dashboard ↗** (socialmediatracker.getgovbot.org, the bots' own dashboard; also in the footer's Made With Govbot column) + "All projects" → the homepage carousel) · Data ▾ (the Follow ▾ menu and the homepage's "Follow along" RSS slide were removed; RSS feeds stay linked from each dashboard) · How Govbot Works · GitHub Repo ↗ (the About page is linked from the footer as "Legacy Site/Documentation"). Its headings are `div.gb-footer-h[role=heading]`, not `<h4>`, because mdbook turns every `<h4>` into a self-link; all footer copy is full-contrast `--gb-text` with green headings (a 30%-black
mix of the page colour in dark mode, the plain `--gb-surface` in light mode so it isn't a grey slab; the
`assets/govbot/govbot-body.webp` mascot logo + brand blurb + a `.gb-social` row of gold-outline social chips —
Bluesky / Threads / X / Instagram, styled in `govbot.css` off the `--gb-gold` tokens so they adapt
per theme — plus Explore / Transparency / Community columns), and the floating `.gb-to-top` liquid-glass "Back to Top" pill —
all wired by the shared `assets/govbot-shell.js` (so every page also loads that script). The active
section is marked `aria-current="page"` in the header's Explore mega-menu (and the top-level How
Govbot Works link on architecture) + the drawer. Each flagship keeps its own **signature hero**
below that shared header: legislation's search hero, elections' waving Illinois flag, architecture's
plain-English pipeline, and hearings' hand-drawn zine hero card (see the hearings paragraph). The per-hero "govbot docs · GitHub repo" links were dropped from
hearings and elections (the footer already carries them). **External-link convention:** any link that
leaves the dashboard (`github.com`, `chihacknight.org`, official-source sites, and the mdBook docs at
`../index.html` — anything outside `getgovbot.org/dashboard/`) opens in a
new tab (`target="_blank" rel="noopener"`) and carries a trailing `↗`; links that stay within
`/dashboard/` (the sibling pages, in-page anchors, RSS `.xml` feeds, deep links) stay same-tab with no
arrow. **Every generated RSS feed** (both
the hearings and elections pipelines) carries an `<?xml-stylesheet type="text/xsl"
href="feed.xsl"?>` processing instruction pointing at the shared stylesheet
`docs/src/dashboard/feed.xsl`, so a browser renders a feed as a readable page (title, subscribe
callout with the feed URL, entry list) instead of a raw "no style information" XML tree — while
feed readers ignore the PI and parse the RSS as usual. Whole-ballot/whole-calendar feeds at the
dashboard root reference `feed.xsl`; granular feeds one directory down reference `../feed.xsl`
(the feed builders in both `main.py`s take an `xsl_href` for exactly this). All four product
pages now link the shared `assets/govbot.css` (dark-mode-first; the legacy `--page`/`--series-N`
tokens are aliased to the civic palette so the existing chart/table CSS reskins automatically) and
share the single shell theme toggle (`[data-gb-theme-toggle]` in `govbot-shell.js`, on the
`localStorage['govbot-theme']` key; each page still inlines the tiny pre-paint snippet in `<head>`
to avoid a flash). The old per-page **"New Design"** skins + toggle (Stripe/Robinhood/Polymarket)
and the per-page 3-button light/auto/dark theme pills have been **retired** — the civic dark-first
design is the single default. On elections and hearings, the long list
sections scroll inside capped-height boxes (`.group .races`, `.sf-list`, `.hgroup-rows`,
`.participation-grid`) so the homepage isn't enormous; the elections "Where the data comes
from" cabinet is **expanded by default** (`<details open>`).

**`deploy-docs.yml` fast path (frontend- and docs-only changes).** The full data pipeline (~40 min) runs
on the twice-daily **schedule**, on **manual dispatch**, and on any **push to main that touches a file
the data pipeline reads** — `actions/**`, `scripts/**`, `schemas/**`, **this workflow file**, seeds, … A
push to main touching **only site files** — anything under **`docs/**`** (the landing, docs pages, the
civic theme `docs/theme/**`, `book.toml`, images, the dashboards, and any future sub-site at
`docs/src/<name>/` → `getgovbot.org/<name>/`), Markdown docs anywhere (`*.md`), the root `llms.txt` /
`catalog.json`, or `.github/**` other than `deploy-docs.yml` — and **every pull
request**, take a **fast path**: a `Determine build scope` step (`git diff` of the pushed range — it strips
those paths, and full-refreshes only if anything else remains; PRs always skip) sets `refresh=false`, and the
pipeline steps are all guarded `if: steps.gate.outputs.refresh == 'true'`, so they're skipped and mdbook
builds + deploys with the committed data. Markdown docs never feed the data pipeline, so a docs-only
change (updating this file included) stays fast; mdbook still rebuilds so any published `.md` page
updates. The committed `data.json` is a tiny sample, the `.gitignore`d artifacts (`legislator_images.json` +
`assets/legislators/`) aren't committed at all, and the committed
`people.json`, `maps.json` and
`elections.json`/`elections.xml`/`elections/` are **old samples** the pipeline never writes back — so a full
build snapshots **all** of them into a rolling `actions/cache` (`govbot-built-data-<run_id>`, restore-key
`govbot-built-data-`) and the fast path **restores** them. (Before Oct 2026 only the bills + gitignored
files were cached, so every site-only deploy put the August hearings and September elections samples back
live — the federal notices vanished — until the next scheduled build.) Safety valve: on a push to main, if that cache
is missing or holds only the sample `data.json` (< 100 KB), the run **falls back to a full refresh** —
so a frontend deploy never publishes stale/sample bills. PRs never deploy, so they just build-check.

The **Elections Happening in IL** page is a *third* pipeline: `actions/scrape-elections/` builds
`docs/src/dashboard/elections.json` (schema `schemas/govbot.elections.schema.json`) — every
office on upcoming Chicago/Illinois ballots (citywide, Alderperson wards 1–50, CPS board
president + subdistricts 1A–10B, and 22 Police District Councils) **plus the Nov 3, 2026
Illinois general election** — U.S. Senate, all 17 U.S. House districts, Governor and the
statewide constitutional officers (Attorney General, Secretary of State, Comptroller,
Treasurer), the 39 Illinois Senate seats up this cycle, and all 118 Illinois House seats.
Those ride five office groups — `us_senate`, `us_house`, `il_exec`, `il_senate`, `il_house`
(added to the schema enum, the frontend `GROUP_META`/`GROUP_ORDER`, and `OFFICE_GROUP_LABEL`)
— and render as their own sections like the Chicago groups. They're `partisan` general-election
races (`ballot_stage: "general"`, ballot date 2026-11-03); each statewide/federal district now has a
locator on an Illinois-outline silhouette (see the scrape-maps paragraph — `buildRaceMap` picks the
space from `maps.json`), and the
news-sourced *potential-candidate* pass is Chicago-only too (`POTENTIAL_GROUPS`) since these
offices already have official post-primary nominees. The ballot *structure*
(offices, districts, ballot dates, and a "why this race exists" note) is a committed seed,
`actions/scrape-elections/elections_seed.json`; the scrapers only *populate candidates* onto
it from official candidate lists (Chicago Board of Elections; Illinois SBE "Who Is Running";
Cook County Clerk, future). A candidate attaches to a race only when office+district resolve
exactly (`race_id_for` — which now also resolves the statewide/federal/General-Assembly offices,
guarded so a bare "Treasurer"/"Senator"/"Representative" still means the Chicago office, never a
statewide one) — unplaceable rows are dropped, never invented, and a race with no
confirmed candidate keeps an empty list + a source link. It also writes a whole-ballot RSS
`elections.xml` + granular feeds under `docs/src/dashboard/elections/` (per office group
`group-<group>.xml`, per ballot date `ballot-<YYYY-MM-DD>.xml`, per race `race-<id>.xml`).
Feed-item titles are **self-describing** (`Mayor · on the Feb 23, 2027 ballot · 3 candidates`)
so a title-only reader/widget conveys the facts; the **per-race** feeds additionally expand into
**one item per official candidate**, the `[UNOFFICIAL]` potential-candidate items, and **one item
per dated election-calendar milestone** (`🗓 Filing deadline — Mayor · Nov 23, 2026` — no "(expected)" or "~"
marker on statutory dates, removed per request to match the site,
date in the title, pubDate kept at build time so readers don't hide the future date) — aggregate
feeds stay one item per race. All feed dates (both pipelines) are published in **Central time
(CST/CDT)** via a shared `America/Chicago` `FEED_TZ` + `_to_822`/`_date_822` helpers.
The page has an "On this page" table of contents; every RSS control reads "Follow this
race (RSS)" in red; each major section carries a thick colored top border; the Legislation
Dashboard's Bill column is plain text (the official-source link lives in the details card, labelled
by whose site it is — "Official Michigan Legislature site ↗", "Official U.S. Congress site ↗",
"Official D.C. Council site ↗"). Each
bill row also has a **"Share"** button beside "Details" (and a **"Share this bill"** pill in the bill
modal, placed **above the Status section** — `.m-sharerow`, not in Sources) that copies the **exact-bill deep link** `legislation.html#bill=<state~session~id>`
(`billShareUrl` → `billKey`); opening it lands straight on that bill's modal (`applyDeepLink`'s
`#bill=` branch → `openDetails`). `#q=<billid>` deep links still work (id lowercased, punctuation
stripped, e.g. `#q=sb813`): they pre-filter the search — which matches ids ignoring
spaces/punctuation — and a `hashchange` listener re-applies the `#q=` filter live. The details card lists each **sponsor/co-sponsor with their current party — the party spelled
out in full and color-coded (`partyTag`: Democratic blue, Republican red, others neutral; a faint tint
of the party color fills the pill) — and seat** (chamber + district, e.g. "Senate District 39"),
resolved from the `people.json` roster: `scripts/build_people_roster.py` emits `[given, full, party, area]`
per legislator (from the Open States people repo — the current party role and current legislative seat;
name fields keep their positions so resolution is unchanged, party/area degrade to "" when
unknown). **Congress is included** (Open States `data/us` → the `usa` key, data.json's federal code)
with federal seat labels from `_federal_area` — "U.S. House · NY-7", "U.S. House · ND at-large" (from
"ND-AL"), "U.S. Senate · Indiana" — so federal sponsors show party + seat too. Offline-tested in
`scripts/test_build_people_roster.py`. The same script's `--by-district docs/src/roster` also writes a
**per-seat roster** — `roster/<state>.json` and `us.json`, current roles only, `{schema, state, generated_at,
people:[{ocd_person, name, given, family, other_names, party, chamber, district, start, bioguide?}]}`
(Congress adds `state`, and `district` is the House number / "at-large" / null for a senator) — a
`.gitignore`d build artifact published at `…/govbot/roster/<state>.json`, restored on the fast path by the
built-data cache, and downloaded by `govbot roster --state <code>` (ETag-cached, `actions/govbot/src/roster.rs`). **Executive roster**: `roster/executive/<code>.json` (`us` = President and Vice President; a state's file also holds its cities' officers with `place` "chi"), `{schema, state, generated_at, officials:[{office, label, level, place, name, given, family, party, start, end, source_url, source_note, checked?}]}`, built by `scripts/build_executive_roster.py` from Open States `data/<state>/executive` and `municipalities`, congress-legislators `executive.json` and the checked-in `scripts/executive_extra.yml` (offices no open roster has; each entry links the office's own page, or the certified results for a term not yet started, and a `checked` date; it drops out when its `end` passes, and the build prints a `::warning::` and exits 3 from 30 days before that unless the next term is checked in too, with `start`. The roster then carries both terms and `govbot audit` shows whoever is in office that day, silently skipping a term not yet started), fetched by the same `govbot roster` (404 = "none published yet", not an error). `govbot audit` adds `executives` (no grade: only `did` items the records show for the office, each cited).
`govbot reps` and `govbot audit` (`src/reps.rs`, `src/query/audit.rs`; contracts `schemas/govbot.reps.schema.json` and `govbot.audit.schema.json`, IL fixture in `apps/desktop/tests/fixtures/audit/`) are the one source for "Audit my politicians" in Desktop's My Politicians tab and the MCP tools `find_my_representatives` / `audit_my_politicians`. `audit` opens only bills named in the issue tag files, matches names with the `query` rules (a bare surname in a floor vote counts as high confidence only when the roster shows exactly one member of that chamber with it, seated by the vote date), and puts the address only on stdin of `reps --address-stdin --yes-send-to-census`; keep notes plain words (Desktop shows them), with machine twins like `coverage.unscored`. The fifteen issue chips (the original twelve, then `lgbtq`, `government` and `technology`, from the site's tuned tags in `scripts/dashboard_tags.json`; Desktop's `ISSUES` list in `src/politicians/mine.ts` has the same slugs) live once, in `actions/govbot/src/issues.rs` (`govbot issues --list|--add|--define`; both Desktop and the MCP's `save_my_values` `presets` call it; edits splice into `govbot.yml` so comments survive): each has `include_keywords` (mostly phrases; a single word also matches its plural, `stem*` is a prefix), `exclude_keywords` and threshold 0.72, because tagging is keyword-driven in practice (embedding scores never beat ~0.5) and `govbot tag` matches include keywords against the bill's title, subjects and abstracts only (not the log action) and exclude keywords against the title only. `--add` replaces a topic only when it equals, in every field, an earlier built-in definition (`OLDER_BUILTINS` fingerprints in `issues.rs`: add the old definition's fingerprint whenever a preset changes); a tuned topic is the person's. Tuning one topic ("Improve tagging quality"; MCP `sample_topic_bills` / `preview_topic_definition` / `measure_topic_definition` / `save_topic_definition` in `actions/mcp/src/tune.ts`; the tools give every count, per-keyword tally and before/after diff the loop needs, and the instructions and the app's request tell Claude not to run Python or any other interpreter, since a person's computer may have none; the three scoring tools send progress frames, because a big state takes minutes and a client's 60 s timeout otherwise fails the call) goes through `src/issues_tune.rs`: `govbot issues --score` (bills on stdin, writes nothing, fixed train/heldout split by bill id so a proposal is measured on bills not used to write it), `--replace --with <file|builtin>` and `--undo`, which keep `govbot_data/issues/changelog.jsonl` (old and new definition plus evidence) and rewrite the topic in place; precision and recall are computed by the tool, never by the model, and labels are about topic, never stance. `govbot tag` scores each bill once per run, from its first log entry, and remembers what it did (`src/tagcache.rs`): each topic's `<session>/tags/<topic>.tag.json` has `scored_under` = the definition hash and the scoring key it was scored with (model + tokenizer by content, plus `SCORER_VERSION` in `tagcache.rs`: bump it whenever scoring changes, e.g. `calculate_composite_score`, keyword rules or what a bill's text is, or old scores stay trusted; vectors have `EMBED_VERSION` the same way), every scored bill's text hash (`text`) and final score (`scores`, matches and non-matches alike, so near misses can be read), and bill and topic vectors are kept by sha256 of their text in `<govbot_data>/index/<repo>/bills/vectors-<model>.bin` (topics in `index/_issues/`). A rerun scores only new topics, changed topics (definition hash differs), and new or changed bills (text hash differs), so the same topics again embed nothing and adding a topic embeds no bill. It spools stdin to `govbot_data/tag-input-<pid>.jsonl` first to know the count up front, prints `Finding bills on your issues: N/M bills (P%)` (at most once a second, and at the end) and a per-topic line saying what was already scored. Desktop should not pass `--overwrite`: that is the manual rebuild-all, and the only way to force a rescore of an unchanged definition. A bill's old match is dropped when a new definition no longer matches it. IL (12,809 bills, 7 topics, tag only, `govbot logs` not counted): first run 81 s, same topics again 5 s, plus one topic 9 s.
The frontend matcher (`matchLegislator`)
resolves a sponsor to that roster entry robustly: it strips a trailing generational **suffix**
("Marcus C. Evans, Jr.", "Joseph P. Addabbo Jr.", "Emil Jones, III") so the surname isn't read as the
suffix, and falls back to a **two-word surname** key ("Ochoa Bogh", "Avila Farias") when the last word
alone doesn't resolve — both were dropping the party on a lot of sponsors across states — while still
refusing to guess an ambiguous bare surname (several "Smith"s → no party rather than a wrong one). It also attaches a top-level
`springfield` list — the **"rules of the game"** (the section is now headed **"The laws that shape your
ballot - from Springfield"** (a plain hyphen, per request), sub-copy "The Illinois laws and bills that shape how elections work, from
campaign finance and voting rules to ward boundaries and school governance." + "Other is Govbot's general
recent Illinois legislative activity."): IL bills from the legislation
`data.json` tagged `elections & voting` or `education` (the elected CPS board, ward/runoff
rules, campaign finance), cross-referenced with `hearings.json` for upcoming ILGA hearings,
shown on the page as context *beside* the races (never mixed into candidate lists) plus a
`springfield.xml` feed. The section is **always shown** when there's any Illinois content
(`revealSpringfield`, ungated like the calendar) and carries **three filter tabs — Elections & voting
/ Education / Other** (the old "All" tab was removed; default is Elections & voting). Elections & voting
and Education merge the curated `springfield` list (which carries ILGA hearing info) with the IL bills
from data.json tagged with that topic (deduped by id, so the tabs stay filled even when the curated list
is empty); **Other**
is the general recent IL activity merged in from the retired standalone section — `state.ilBills` (all
tracked IL bills) minus anything already tagged elections/education, newest recorded action first. **Every
tab shows only bills with activity in the last 6 months (`SF_RECENT_DAYS`, newest first) and is capped
at `SF_MAX_PER_TAB` (9)** to stay scannable. The one `#sf-search` box (its own full-width
row so its placeholder isn't clipped) filters within the active tab (id/title/sponsor/action/tags). Each
Springfield bill card (`renderSpringfieldBill`) leads with an **"IL" badge before the bill id**, its
**topic tags as colored-dot chips** (`sfTagColor` → the shared `ilTagColor`, so a topic reads the same
color as on the legislation site — Other bills carry general topics like housing/healthcare), and a
trailing **"↗"** marking that it opens in a new tab, and is **clickable** — the
whole card opens that bill's **full details** (its modal on the legislation dashboard, via
`legislation.html#bill=il~<session>~<id>`) in a **new tab** so it doesn't replace the elections page
(the inline "View on Legislation Dashboard" / "Bill
page ↗" links were removed, and the witness-slip link `stopPropagation`s so it doesn't also open the
bill). `deploy-docs.yml` runs this after `data.json`+`hearings.json` are
built so it reads the fresh copies. Fail-soft: with sources down the seed's structure still
ships (empty rosters/springfield), and the deploy keeps the committed sample unless the
fresh run produced candidates or Springfield bills. Parsers are offline-snapshot-tested:
`python3 actions/scrape-elections/test_scrape_elections.py`.

Per-race **locator maps** come from a separate action, `actions/scrape-maps/`. It builds
`docs/src/dashboard/maps.json` in **two coordinate spaces**: a **`chicago`** space (ward
`p293-wvbd` + police-district `24zt-jpfn` boundaries from the City of Chicago Portal, keyed to the
ward / police-council races) and an **`illinois`** space (a statewide silhouette from Census
TIGERweb — the IL state outline, plus the **IL Senate/House 2026** (`SLDU`/`SLDL`, Legislative
layers 1/2) and **U.S. House 120th** (`CD120`, layer 0) districts, keyed to the `il-senate-NN` /
`il-house-NNN` / `us-house-il-NN` races; the Chicago space also carries the **CPS board subdistricts
1A–10B**, keyed to `cps-board-member-Nx`). Each district is tagged with the places it covers, in two
lists: the **Chicago neighborhoods it touches** — Census community areas (`igwz-8jzy`) matched by
grid-sampling the district's Chicago overlap (`district_neighborhoods`), so a statewide/downstate
district carries an empty list — **and the Illinois counties it covers** (the non-Chicago "hoods"),
from Census TIGERweb **Counties** (`State_County` layer 1, `NAME` = "Cook County", …) matched by
grid-sampling the district's own bbox (`district_counties`/`build_county_index`, **not** clipped to
Chicago, so a downstate district still names its counties). A Chicago-area district thus carries both
lists (e.g. a Chicago U.S. House district names its neighborhoods **and** Cook/Will/…); a downstate
one carries only counties. Output: `{view, context, il_view, il_context,
districts:{<id>:{kind,label,space,paths,neighborhoods,counties}}}`. Everything is projected +
Douglas-Peucker-simplified at build time (TIGERweb also trims server-side via `maxAllowableOffset`) so
the file stays ~170 KB and the browser just draws SVG paths. **No government authority publishes the CPS subdistrict boundaries, so those 20 polygons come
from Chalkbeat's public 2026 CPS-board-map GeoJSON (`districts-20-centroids.geojson`, `sub` property)
— the one non-government source, used because it's the sole published geometry; a fetch failure just
leaves CPS races map-less (geometry is never invented).** The frontend
`renderRaceMap`/`buildRaceMap` pick the space from `entry.space`, draw the highlighted **pulsing**
district (`.map-dist`), list **all** the places it touches under two **titled categories** — a
**"Chicago neighborhoods"** group and a **"Counties"** group (`.map-hoods`), each with its category
label (`.mh-label`) as a **highlighted gold, bold, uppercase title on its own line** above the list
(the values stay full-contrast), and extra vertical gap between the two categories — each complete (no
"+N more" truncation; the old "Boundary: City of Chicago" caption was removed), and give the tall IL silhouette
a taller SVG (`.race-map--il`). The maps use one accessible **gold-base / green-highlight** scheme in
both themes: the base silhouette (state or city wards, `.map-ctx`) is filled/edged in **gold**
(`--gb-gold`) with a gold panel border, and the highlighted district (`.map-hi`) is
**green** (`--series-4`) — independent of the per-office `--gc` colour — so the highlight always
pops against the gold base in light and dark mode. On the statewide silhouette a single IL Senate/House/congressional
district is only a few px, so `buildRaceMap` thickens the IL highlight stroke (`.race-map--il .map-hi`
~18u) and **pulses it 16→30u** (`@keyframes rm-pulse-il`) so even a small district reads. **No locator
ring is drawn on any statewide map** — U.S. House, IL Senate and IL House all rely on that thick pulsing
green highlight (the earlier `.map-loc` ring + `pathsCenter` centroid helper were removed per request;
the thick pulse keeps a small district findable without a circle).
**These locator SVGs are built lazily**: because the base outline (city wards, or the IL silhouette)
is redrawn inside every map, eagerly rendering all revealed races' maps was the dominant DOM/paint
cost on mobile — so `renderRaceMap` returns a sized placeholder (`.race-map-ph`) that a shared
`IntersectionObserver` (`_mapObserver`, 400px margin) swaps for the real `buildRaceMap` SVG only when
the card scrolls near the viewport (renderGroups unobserves discarded placeholders; no-IO browsers
build eagerly). Relatedly, the several data files that land at load (maps/people/il_summaries)
re-render through a **rAF-coalesced `scheduleRender()`** so a burst of arrivals is one rebuild, not
several. Fail-soft: a portal/TIGERweb outage leaves the committed `maps.json` in place. Pure helpers
(projection, `point_in_rings`, `district_neighborhoods`, `district_counties`, the id mappers) are
offline-tested: `python3 actions/scrape-maps/main.py --self-test`.

**Official candidates** are populated from the Chicago Board of Elections' authoritative
**Candidate List PDF** (linked from `chicagoelections.gov/getting-ballot/candidates`; the BOE
publishes the roster only as a PDF). `deploy-docs.yml` installs `poppler-utils` and
`main.py --enrich-candidates-boe docs/src/dashboard/elections.json` auto-discovers the newest
`Candidate List_<date>.pdf`, extracts it with the `pdftotext` **system tool** (shelled out like
DuckDB — no Python dep, so the stdlib-only rule holds), and merges candidates. The pure
`parse_boe_candidate_list(text)` keeps a candidate only when its office header resolves to a
Chicago-seed race (`_boe_office_race` → `race_id_for`); the statewide/federal/judicial/county
offices on the same ballot are ignored. Two guards make that safe: `race_id_for` requires an
education signal for the CPS board (so the **Cook County Board president** never resolves to the
CPS president), and `_boe_office_race` requires the word "City" for the treasurer/clerk (so the
**statewide Treasurer** is never misread as the Chicago City Treasurer). On the Nov 2026 ballot
this yields exactly the CPS races (president + 20 subdistricts 1a–10b, 42 candidates); it's
forward-compatible, so when the **2027 municipal** candidate list publishes it will populate
mayor / alderperson wards / police district councils / city clerk & treasurer the same way (no
2027 official roster exists yet — filing is Nov 2026). Offline-tested against
`__snapshots__/raw/boe_candidate_list.txt` (`pdftotext -layout` text incl. statewide + municipal
examples; the shell-out lives only in the fetch wrapper). Runs before the money step (so
committees can match) and before the RSS feeds are rebuilt. Fail-soft: no poppler / no PDF leaves
rosters as they were; committed sample empty.

**General-election nominees** (the 2026 statewide / U.S. Senate & House / General Assembly races)
are populated by `main.py --enrich-candidates-wiki docs/src/dashboard/elections.json` from
**Wikipedia's per-office election pages** (`WIKI_NOMINEE_PAGES`). ISBE has no bulk candidate
download, so this reads the certified nominees off the structured wiki markup — statewide/U.S.
Senate from the election infobox (`_wiki_infobox_nominees`), U.S. House from each district's
general-election infobox (`parse_wiki_ushouse`, so independents are included), and the General
Assembly from each district's "General election results" box, else the winner of each party
primary, else a *confirmed* "incumbent … running for re-election" narrative
(`parse_wiki_legislature`) — and each nominee carries the page it came from as its `source`
(the pages themselves cite the ISBE candidate list, preserving lineage). Attachment is by seed
`race_id` (a district not up in 2026, or one Wikipedia hasn't filled in, simply stays empty —
never guessed), dedup by name, flips the race to `on_ballot`. `deploy-docs.yml` runs it right
after the base build (before the BOE step, the money step so committees can match, and the feed
rebuild). Pure parsers are offline-snapshot-tested against `__snapshots__/raw/wiki_*.txt`;
fetching is fail-soft (an unreachable/edited page — or a rate-limit — contributes nothing).

**Campaign money** (Illinois SBE) attaches to each candidate via the SBE ID crosswalk
(candidate → `Candidates.txt` ID → `CmteCandidateLinks` → `Committees` → latest
`D2Totals` row): receipts, spending, cash on hand (never fuzzy dollar matching).
`Candidates.txt` holds one record per person **per office they ran for**, so the match is by
**office + district too** (`sbe_office_for(race_id)` → SBE Office/DistrictType/District; surname +
first initial via `_person_key`, so "Kam" finds "Kambium E") — a name-only match had given Mike
Frerichs (Treasurer) his 2000 "for County Board" committee and Kam Buckner (IL House 26) his 2023
mayoral one. Two different people for the same office are skipped, never guessed; only **active
candidate committees** count (`TypeOfCommittee == "Candidate"`, `Status == "A"` — not closed
committees from old races, nor party/ward organizations a candidate chairs). `source_url` links
that committee's own SBE page (`CommitteeDetail.aspx?id=`). A D2 covers one reporting period, so the
page labels SBE figures "💵 Latest report: Raised · Spent · Cash on hand" and "checked <date>".
**U.S. House / Senate money comes from the FEC** (`build_fec_index`): the FEC's keyless bulk
"All candidates" summary `weball26.txt` (fec.gov/files/bulk-downloads/2026/weball26.zip, ~200 KB,
downloaded by the same deploy step into the money dir; pipe-delimited, columns `_FEC_*`) — two-year
**cycle totals** (receipts, disbursements, ending cash) through the candidate's latest report. Matched
the same strict way (`fec_office_for`: H/S + IL + district; surname + first initial **or nickname**, so
"Bill Foster" finds "FOSTER, G. WILLIAM (BILL)"; two FEC ids for one person → skipped). Money records
carry `source` ("SBE"/"FEC") and, for FEC, `through` (report end date); the page shows "💵 This
election cycle: …" + "FEC filing ↗ · through <date>" (the candidate's fec.gov page). On the Oct 2026
data: 170 candidates with money, 32 of them federal; Frerichs → "Friends of Frerichs", Buckner →
"Friends of Kam Buckner". **One person written two ways is one candidate:** `same_person` (same
surname + same first name or nickname: "Sonya Harper"/"Sonya Marie Harper", "Jonathan Jackson"/
"Jonathan L. Jackson") and `add_candidate` (keeps the fuller name, fills missing fields) are used by
`assemble`, `merge_candidates` (BOE) and the Wikipedia nominee step, and potential candidates graduate
out by the same rule — the Oct 2026 data had 9 such duplicates. A **joint ticket** on the BOE list
("JB Pritzker & Christian Mitchell", Governor + Lt. Governor) is read as its first name, so it folds
with "JB Pritzker" from Wikipedia (the ticket name is kept as the fuller one). The locator caption for statewide offices (`il_exec`, U.S. Senate — flagged `is_citywide`
because every Chicago voter has them) reads **"Statewide & citywide · All of Illinois, including
all of Chicago"**, not "Citywide · All of Chicago". Because the SBE bulk files are ~70MB, `deploy-docs.yml`
runs it as a **separate step gated on candidates being present** —
`main.py --enrich-money docs/src/dashboard/elections.json --money-dir <sbe-files>` — so the
committed sample (empty rosters) carries no money. elections.il.gov sometimes answers **403 to GitHub's runners** (Oct 2026: 3 of 4 files blocked, so only FEC money shipped), so each SBE file is retried (curl's own `--retry` skips a 403) and a file that still fails falls back to the **last complete set**, kept in an `actions/cache` (`sbe-money-<run_id>`, saved only when all four downloaded fresh). Parsers/aggregation are offline-tested
in `test_scrape_elections.py`.

**Results** (post–Election Night) are scaffolded: each race can carry a `results` block
(per-candidate votes/%/winner, precincts reporting) attached by
`main.py --enrich-results <elections.json> --results-file <csv>` from the authority's
results export (Chicago BOE / Cook County Clerk). Header-driven + fail-soft; it counts every
reported candidate (official results are authoritative) and flags a winner only when the
source does — never projected. The deploy step runs only when the `ELECTION_RESULTS_URL`
repo variable/secret is set, so it is inert until an election happens. This completes the
"five drawers" per race: map · candidates · money · results · context (Springfield).

**Potential candidates** (unofficial) attach a *separate* `potential_candidates` list per
race — names the press reports as running/exploring/rumored before filing opens, kept strictly
apart from the official `candidates` list. They surface in the **per-race RSS feeds** as items
prefixed **`[UNOFFICIAL]`** and linked to a source article (a rumor can't be mistaken for a
ballot record), but are kept out of the whole-ballot/group/ballot aggregate feeds. Once a name
is confirmed on the official list it **graduates out** of potential — `build_potential` drops
any name already in that race's official `candidates` (populated earlier in the deploy by
`--enrich-candidates-boe`), so a filed candidate never double-lists as both official and rumored.
`main.py --enrich-potential <elections.json>` reads **Google News' public RSS search** (the
"internet"; raw social-platform scraping is not TOS-safe/reliable, so it is out) and attaches a
name only when a headline both names a person beside a candidacy verb (→ status
`announced`/`exploring`/`reported`) *and* references the race — its office keyword plus, for a
district race, its district token (word-boundary matched, so "5th ward" ≠ "25th ward").
It also recognizes a **mid-term appointment/confirmation** to a seat (→ status `incumbent`):
the appointee is captured (e.g. "Mayor Brandon Johnson's pick, **Anthony Quezada**, to replace
… 35th Ward Alderman …" → Anthony Quezada), never the owner of the pick (the mayor) nor the
outgoing member ("to replace …"). Appointment patterns run only for seat-specific district
races — not citywide ones, where a bare "mayor"/"clerk"/"treasurer" is usually just a title —
so a ward appointee never leaks into the mayor's race.
Honorifics are stripped ("Rep. Mike Quigley" → "Mike Quigley"), office/place/calendar words are
rejected as names, and every name carries its source article(s) {title, url, publisher, date};
a sourceless name is dropped — nothing is invented. Extraction is tuned for real local-outlet
headlines: verbs match case-insensitively (title-case "… Launches …", "… Running …"), an adverb
between the name and the verb is skipped ("Aida Flores **Again** Running"), and names are gated
against truncation (a trailing initial or split particle like "Matthew J. O" / "Daniel La") and
against verb/event words captured as a name. A **negated** candidacy is dropped, not surfaced
("… O'Shea **Won't** Seek Reelection", "will not run") — the check is local to each match, so a
compound headline naming a retiring incumbent *and* a real challenger keeps only the challenger. Queries: one pooled query per office group
for cross-cutting coverage, **plus a per-race query for every district race** (`Chicago alderman
"45th ward" candidate 2027`, etc.) so each ward/subdistrict/police district gets its own coverage
pool, plus one per citywide office. A bigger pool never loosens the match — the strict office +
district gating is unchanged, so most down-ballot races legitimately stay empty until candidates
actually appear in the press (2027 filing opens Nov 2026); the lists fill in on the twice-daily
refresh as coverage grows. Fail-soft (sources down → empty lists), committed sample empty.

**Article bodies** are parsed too (on by default; `--no-article-bodies` opts out), because a
headline often omits the candidate's name while the prose states it ("Meet the 28-year-old
lawyer running to represent the 23rd Ward" → *Leonardo Rojas-Banda* is only in the body). For a
few race-relevant articles per race (headline references the race **and** reads like candidacy
coverage — capped per race and per run), `enrich_potential` resolves the Google News link to the
publisher URL via Google's `batchexecute` endpoint (`resolve_gnews_url`; the RSS `<link>` is an
opaque token, so a plain GET only yields Google's interstitial), fetches the article, and reduces
it to text (`html_to_text`). `extract_candidacy_body` then runs the **same** strict
name+candidacy-verb gate as headlines — plus a prose-only appositive pattern ("Name, a <role>,
<verb>", anchored on a/an/the) — but keeps a name only when (1) the race is referenced within a
short window of the match and (2) the surname recurs in the article (a real subject, not a passing
mention). Every step is fail-soft (a 403/parse failure just skips that body); `build_potential`
takes the fetched bodies as an argument so it stays pure and offline-testable, and the fetchers
are injectable. A curated, news-sourced `potential_candidates` entry may also be **seeded** in
`elections_seed.json` (preserved by `assemble()`, merged forward by `--enrich-potential`) as a
durable backstop for a name the automated pass can't reliably catch. The
frontend renders it as a collapsed, dashed-amber block under each race, headed just "💭 Potential
candidates" — the old "Unofficial · from news / N names" subtitle and the disclaimer paragraph were
removed as clutter, since every name already carries its own status chip ("Announced" …) and source
links. A potential candidate also carries an optional **`party`**, shown as the same color-coded
`partyPill` the official candidates use — but **only when the source text stated it right next to the
name** ("Democrat Jane Doe", "Jane Doe (D-Chicago)", "Jane Doe, a Republican"): `extract_party_near`
reads a party label that *touches* the name and never infers one from a party word elsewhere; a
curated `party` seeded in `elections_seed.json` (or carried from a prior run) is preserved. `deploy-docs.yml` runs it right after the base elections build
(independent of official candidates), twice daily. Parsers are offline-tested in
`test_scrape_elections.py`.

**Party display.** The **"Partisan / Non-partisan" race badge was removed** (the Chicago municipal
races are only nominally nonpartisan). Every candidate's party now shows as a **color-coded
`partyPill`** — the party name itself, no "Party:" label — placed **next to the name** (Democratic
blue / Republican red / else neutral, `partyClass`). The same pill is used for official candidates
(`renderCand`), the current-incumbent box, and potential candidates (when the source stated a party).

**No dupes with the side panel.** The Chicago-map "On this ballot" side panel already shows a
voter's citywide + statewide (`il_exec`) + U.S. Senate + CPS-**president** ballot in full — **plus
their Alderperson** (the map resolves the `council` race per ward via `cmWardRace`) — so all of those
are **omitted from the bottom race sections** (`inSidePanel(r)` filters them out of `render()`'s race
list; `council` is included). The remaining address-specific district races — `il_senate`/`il_house`,
`us_house`, CPS subdistricts, police district councils — can't be pinned from a ward alone, so they
still browse below (the map's `cmDistrictNote` "open the full ballot below" note points at them). A
global-search `#race=<id>` deep link to a side-panel-only race (which is no longer in `#groups`) falls
back to scrolling to the "Find your ballot" map (`#chimap`) once, so the reader can pick their ward and
see it there.

**Browse by office → race popup.** The bottom of the page is a **grid of office cards** (`.office-cards`,
`renderGroups` → `officeCard`): one card per office group in view (CPS Board of Education, Police District
Councils, IL Senate, IL House, U.S. House). Each card shows the office icon/name, its **race + candidate
counts**, a short **blurb** (`GROUP_BLURB[g]` — each explains what the body does and **why the office
exists**: e.g. the elected CPS board's role over the schools, "22 police districts × 3-seat councils =
66 seats", the IL Senate/House as the Springfield chambers, the U.S. House as Congress's lower chamber)
and the office's **full election timeline** (the shared
`renderTimeline` `.tl` component with the pulsing current node — every race in a group shares its ballot
cycle, so the first race's `timeline` is used), plus a "View full details and candidates →" affordance.
Each office card carries a **full 4-sided border** (`.office-card` `border: 2px solid var(--gc)`),
**alternating green / gold** card by card (`OFFICE_ACCENTS` → `--el-green` `#3DDC84`/`#0B7D45`,
`--el-gold` true gold `#E5B94E`/`#8A6100`; `officeMeta(g)` swaps the group colour for its card's
accent, and the office's popup + race cards use the same colour). Every text element in the office
cards, popups and the ballot side panel passes **4.5:1 contrast in both themes** (checked with an
automated audit): status chips (`.pc-sig`, `.pchip`, party, ballot date) use full-contrast text on a
coloured border + tint, money/source/news links use `--gb-link`, the "Chicago neighborhoods / Counties"
labels use `--el-gold`, and timeline check-dots / "★ First elected" use `--gb-on-primary` on `--el-green`.
The hero copy (tagline, "Next election" line, the "Live now" coverage note, the "Data as of" pill — via
`header.top p`) and the office cards'
race/candidate counts (`.oc-count`) are all full-contrast `--text-primary`, not dimmed.
A **legibility rule at the end of the stylesheet** (so it wins by source order) sets these to full
contrast (`--text-primary`), not dimmed: the office-card descriptions (`.oc-blurb`), the Chicago-map
"Click a ward…" hint (`.cm-empty`), the election-calendar card copy (`.calendar` `.cal-*`/`.tl-*`), and
all body text in the Springfield ("rules of the game") and "Where the data comes from" cabinet sections. Every link in that **"Where the data comes from"** cabinet (`.cabinet a`) uses the readable
`--gb-link` colour, bold and underlined, in both themes (they were small default-blue text); its intro
says "a cabinet" in plain text (no bold). The card/popup
title comes from `GROUP_CARD_LABEL[g]` when set, else `GROUP_META[g].label`: the CPS card is titled
**"CPS Board — Subdistrict Members"** because it holds only the 20 district seats — the board
**president** is a separate citywide (at-large) race shown in the ballot side panel, not a subdistrict
office — while the shared `GROUP_META` label stays "CPS Board of Education" for the side panel/search.
Clicking a card
(a real `<button id="grp-<g>">`) **opens a popup** (`openGroupModal` → a body-level `.group-overlay`
`role="dialog"` built once by `ensureGroupOverlay`, `body.gm-open` locks scroll, Escape / ✕ / backdrop
close, focus returns to the opener) listing **every race in that office** as a flat card
(`renderRace(r, meta, {hideTimeline:true, hideWhy:true})` — the office card already carries the timeline
and blurb, so the per-race timeline and `why_note` are suppressed). Offices with
many races get an in-popup filter (`#gm-search`, gated by `SECTION_SEARCH_MIN`) that matches **almost
anything about a race** (`raceHaystack`): office/district, every candidate & potential candidate (name
+ party + status), the current incumbent, the **Chicago neighborhoods and Illinois counties** the
district covers (from `state.maps`), the "why this race" note and the ballot stage/date — so a reader
can filter a big office by a candidate, a neighborhood or a county name. `renderGroups` keeps an
open popup in sync with the current filters (`fillGroupModal`) or closes it if its office drops out.
Some offices also carry official **"find your district by address" source links** at the top of the
popup (under the search, `.gm-sources` from a per-group `GROUP_SOURCES` map, external → new tab + ↗):
the **CPS Board** popup links the official CPS Board member map, the **Police District Councils**
popup links CPD's "Find Your District" address tool and the City Data Portal police-district boundary
dataset, the **U.S. House** popup links the official House.gov "find your representative" district
lookup, the **IL Senate** popup links the ISBE District Locator (ArcGIS), and the **IL House** popup
links the ISBE "find your elected officials" address search — the in-popup map is approximate, so
these are the authoritative address lookups. When an office has such a top source, the **per-race
"Official source ↗" link is dropped from each race card** in that popup (`hideSourceLink` passed from
`fillGroupModal`), leaving just the "Follow this race (RSS)" button — the source on top makes it
redundant; the Chicago-map "On this ballot" side panel still shows the per-race source link. (For
reference: there are **22** police district councils, one per active Chicago police district — the
numbering runs 1–25 but skips the long-closed districts 13/21/23 — three seats each = 66 members; and
the O'Hare-area districts genuinely straddle the county line, so CPS subdistrict 1A and police district
16 correctly list **Cook + DuPage** counties in `maps.json`. The **IL Senate shows 39 of 59
districts** on purpose — under the staggered term schedule only 39 seats are up in 2026; the other 20
(districts 1, 4, 7, 10, …, 58) are mid-term, next up 2028. This exact set of 39 was verified against
the "2026 Illinois Senate election" Wikipedia district sections, and the IL Senate source-link note
states it so a reader doesn't read the gaps as missing races.)
Inside the office popup **all body copy reads at full contrast** — a legibility rule promotes the
office-card timeline (`.oc-tl`) and every popup race's dimmed text (`.gm-body` — timeline
labels/notes/future dates, the map caption, the neighborhoods & counties, the "why" note, the
candidate money/committee/mini lines) to `--text-primary`, leaving only meaning-colour (party/status
pills, money value, links, the pulsing timeline dot) tinted.
**Popup scroll perf:** the overlay uses a solid dim (no `backdrop-filter: blur`, which re-rasters every
scroll frame and janked desktop), the race cards get `content-visibility:auto` (off-screen cards with
their Chicago SVG maps are skipped), and the highlighted-district pulse animates `stroke-width` only (an
animated `drop-shadow` filter re-rastered each map every frame).
Deep links open the popup: `alignDeepRace` maps `#office=<group>` / `#race=<id>` to the office, opens its
popup once (`state._deepModalOpened`), then scrolls + flashes the specific race inside `#gm-body`; a
side-panel race (citywide/statewide/U.S. Senate/CPS-president/alderman — no office card) opens **on its
own in the same popup** (`openRaceModal` / `fillRaceModal`, full-width `.gm-body--one`, kept in sync on
re-render via `state._gmRace`), so a global-search result lands straight on its race. The office popup's
search (`#gm-search`, "Search candidates, districts, neighborhoods…") matches **every word in any order**
against `raceHaystack`, which now includes the roster incumbent of an empty IL Senate/House seat too.
**The "Find your ballot" side panel has a name search** (`#cm-search`, `cmSearchBox` / `cmFilterItems`):
with a ward or neighborhood picked it narrows that ballot's race bars; with nothing picked it searches
**every race on the page** (up to `CM_SEARCH_MAX` = 30 bars, by election date); each hit shows
"Matches: <names>" (`cmMatchedNames`) under its bar, and "No race … matches" when nothing does. `.group-overlay` sets `display:flex`, so a `.group-overlay[hidden]{display:none}` rule
re-asserts `[hidden]` (same pitfall as `.gb-state`).

**Race-card detail** (`renderRace(r, meta, opts)`, shared by the office popup and the "On this ballot"
map panel — it renders **flat**: office/district, badges, map, candidates/incumbent, potential candidates,
and — unless `opts.hideTimeline` (the office popup) — the timeline, then sources. Each locator **map
highlights the race's real district** (`buildRaceMap`, from the committed `maps.json` geometry) — a
Chicago ward/police district on the city map, or an IL Senate/House/U.S. House district on the
statewide silhouette — with a **pulsing** highlight (`.map-dist` → `@keyframes rm-pulse`, off under
`prefers-reduced-motion`) and the **Chicago neighborhoods** it touches beneath it (see the scrape-maps
paragraph above); so every office card's races now carry a map — police councils, IL Senate/House,
U.S. House and the CPS subdistricts (the last from Chalkbeat's published 2026 board map).
Each card leads with a **"👥 N candidates"** badge (the confirmed-candidate count),
and for a race with **no confirmed candidates** shows the
**current incumbent** with a "CURRENT INCUMBENT" tag, resolved from whichever source covers the seat:
- **Chicago aldermen (`council`)** — from the race's own `incumbent` field, populated at deploy by
  the pipeline (see below). Chicago City Council is nonpartisan, so no party pill.
- **IL Senate/House** — from the shared people roster: the elections page fetches `people.json`
  fail-soft and indexes `il` by area, so `"Senate District N"` / `"House District N"` match a
  legislator exactly (with party).

The frontend prefers `race.incumbent` (data) over the roster lookup. CPS board / police district
councils have no published roster, and federal races already carry candidates, so those show no
separate incumbent box.

**Incumbents enrichment** (`main.py --enrich-incumbents docs/src/dashboard/elections.json`): the only
Chicago office with a clean, current, authoritative roster is the City Council, so this pass attaches
`incumbent {name, party:"", source}` to each `council` race from the **City Data Portal "Ward
Offices" dataset** (`htai-wnw4`, the same portal the maps action uses) — `parse_ward_offices` maps
each ward to its sitting alderperson, flipping the dataset's `"Last, First"` to natural order. Added
to the elections schema as an optional per-race `incumbent`. `deploy-docs.yml` runs it right after the
Wikipedia-nominee step, fully fail-soft (a portal outage attaches nothing; committed sample carries
none). Offline-tested with an injected roster in `test_scrape_elections.py`.

**Party enrichment from Wikidata** (`main.py --enrich-party docs/src/dashboard/elections.json`): the
Chicago municipal offices are legally **nonpartisan**, so no official/City dataset carries a party.
Wikidata is the one documented, structured public source (its `P102` "member of political party" —
the same kind of keyless public API the photo pipeline uses, never a scrape). This step fills a blank
`party` two safe ways and **never guesses**: (1) **aldermen** — a SPARQL enumeration of the *current
holders of the "Chicago Alderman" office* (`Q47500326`), joined to our known ward roster by name
(`parse_wikidata_alderman_parties` → `{name_key: party}`; enumerating by office means no name-match
risk); (2) **citywide candidates** (`_PARTY_PER_NAME_GROUPS`) — a strict per-name gate
(`wikidata_party_for_name`) that keeps a party only when a **single** Wikidata entity confidently
matches: a human (`P31=Q5`) whose label carries the surname AND whose English description carries a
place/office signal (`chicago`/`alderman`/`city council`/`illinois`) — so the "Pat Dowell → Illinois
House namesake" and "John Smith → three different people" traps resolve to nothing. Partisan races
already carry official party and are skipped; CPS-subdistrict / police-council candidates are obscure
and effectively never in Wikidata, so they aren't looked up (no wasted calls). `_norm_party` maps a
Wikidata label to the site's short form ("Democratic Party"/"Democratic Socialist…" → "Democratic",
etc.). Coverage is only as good as Wikidata (today a handful of aldermen), so it fills in over time.
`_wikidata_json` retries 429/503 with backoff and stays polite; the whole pass is fully fail-soft (the
Wikidata query service being down — as during its 2026 WDQS outage — attaches nothing, never a wrong
party) and runs right after the incumbents step in `deploy-docs.yml`. Offline-tested with injected
search/entity/SPARQL fetchers in `test_scrape_elections.py`.

## govbot Development

`govbot locate` (`actions/govbot/src/locate.rs`) turns a stdin address into `home:` district ids in govbot.yml via the Census geocoder and keeps nothing else; layer names are matched by suffix and the response fixtures live in `actions/govbot/tests/fixtures/census/`.

```bash
cd actions/govbot
just setup           # Install Rust toolchain and dependencies
just test            # Run snapshot tests
just review          # Review snapshot changes (insta)
just govbot logs     # Run CLI in dev mode (uses mocks/govbot_data)
just mocks wy il     # Update mock data for testing
```

**Layout folder names** (`country:us/state:<x>`) are built and parsed only through `actions/govbot/src/layout.rs`; Open Civic Data ids keep their `:`. On Windows, which can't hold `:` in a file name, the disk spells them `country_us/state_wy` and govbot writes a clone's files itself (`src/checkout.rs`, bare repo in `<folder>/.git`, `.git/govbot-written` names the commit the files match). Every tree name is checked before it touches the disk, since git's own checkout checks are bypassed: `..`, `\`, `.git`/`git~1` or a device name fails the write; a name Windows can't hold (`?`, trailing dot) or a case clash is left out and listed in `.git/govbot-skipped` (`checkout::skipped`), and `query`/`logs` note the count once per repo on stderr (`checkout::note_skipped`); anything that leaves the machine (citations, `sources.log`, RSS guids) goes through `layout::repo_path` and keeps the `:` names.

`govbot index bills|people|all [--dry-run | --commit-manifest] [--ids] [--jobs N]` and `govbot index status` (`src/index/`) reports which bills were added/changed/removed since each index was built, from a per-repo `<govbot_data>/index/<repo>/<kind>/manifest.json` of sha256 input hashes (`--dry-run`: report only; `--commit-manifest`: record without building). Without either flag it **builds the bills keyword index** (stage 1) and then **its vectors** (stage 2, `--stage bm25` skips it) of each cloned repo (`src/index/bills/`): each bill's best non-amendment version (`corpus.rs`, via `scan::for_each_bill_in`, so shadowed sessions are read once; read from the bill's `substance.jsonl` `state_text`/`pdf_text` lines when it has one, as every two_branch repo does, else from `files/*_extracted.txt`; passages cite the original document's path (only a file under that bill's own `files/`, no `..`, absolute path or symbolic link, else the citation is `substance.jsonl`: the path is data from a cloned repo, `corpus::confined_in_repo`) and take `redline` from the line's `deleted_words_unmarked` caveat (`lost_redline` asks the line first, whether or not the original is on disk); `version_rank` knows each state's stage words, "Enrollment", "As Passed by the House", "Bill Text") is cleaned (`clean.rs`), cut into ~110-word passages with an identity line each (`chunk.rs`; a new passage starts at each section heading: "Section N." only at a line's or sentence's start, so a cross-reference like "section 3 of the Act" doesn't cut one), tokenized (`tokenize.rs`) and written by `bm25.rs` into `index/<repo>/bills/bm25-<key>/` (meta.json, bills with each one's first document, docs, doclen, terms, postings; format 2; postings spill to sorted segments past 32 MB and are merged, so memory stays ~100 MB). `bm25.current` names the live folder and is replaced in one rename. The key is the format, chunk settings, `chunk::CHUNKER_VERSION` (bump it whenever `split` cuts the same text differently; meta.json's `chunker` then makes `index status` say outdated), HEAD commit and sessions read; the same key skips the repo (`status: current`), and a repo without a commit (the mocks) always rebuilds. The overlap carries the trailing whole paragraphs that fit in 22 words, else the last 22 words, never more. Each bills row gains `bm25: {status, bills, bills_without_text, passages, terms, seconds}`. **Vectors** (`src/index/bills/vectors.rs`): every document (passage: identity line + text; identity line alone) gets a 384-number all-MiniLM-L6-v2 vector (the `govbot tag` model, downloaded to the data folder the first time by `embeddings::ensure_model_files`, from one pinned Hugging Face commit with each file's SHA-256 checked; files already there are checked once too and remembered in `model.verified`; a search loads the model only when both files pass that check (`embeddings::pinned_model_files_present`); one that differs is refused with a message to delete it, never overwritten, so govbot works without the model meanwhile) in `vectors.bin` beside the keyword files, with `vectors.done` (a byte per document) and `vectors.json` (model, done, docs, truncated at 256 tokens); embedded in blocks of 512, each written and flushed before it is marked done, so a stop loses one block and the next run carries on; a rebuilt index first copies the vectors of unchanged text from the old one (`carry_over`, by sha256 of the text). One repo at a time, the model on every core (or `--jobs`/`GOVBOT_JOBS` threads when given); ~80 documents/s on 20 cores, so Illinois takes about an hour; rows gain `vectors: {status, docs, already, embedded, truncated, seconds}`, events `vectors-start/-done/-failed`. `GOVBOT_EMBEDDER=fake` (tests: a word-hash vector, instant) replaces the model. **The job** (`src/index/job.rs`, the `contribute_daemon` pattern): a build or `--commit-manifest` holds `index/index.lock` (a second one stops with a message; `--dry-run` takes no lock); `--jobs N` / `GOVBOT_JOBS` repos build at once (default one per core, at most 4, and on Linux no more than half of `MemAvailable` / 128 MB; measured ~55 MB per extra job); a repo that fails is a `bm25: {status: "failed", error}` row, not recorded in the manifest, the rest still build and the command exits non-zero; each build appends `start`, `repo-start`, `repo-done`, `repo-failed`, `finish` to `index/events.jsonl` (`contribute_daemon::append_event`). Killing it is safe and running it again resumes (current repos are skipped, half-built folders removed). `govbot index status` prints `{running, last_run: {state: running|finished|stopped, repos_done, repos_total, in_progress, interrupted, failed, ...}, repos: [{repo, jurisdiction, bills: {index: ready|outdated|missing|unreadable, ...}}]}` (`IndexState` in `bills/build.rs`, shared with `query passages`' coverage). Low priority is the launcher's job (`nice govbot index bills`; Desktop sets it). **`govbot query passages --text "…" [--jurisdiction il,wy] [--session S] [--limit N]`** (`src/query/passages.rs`, shape in `schemas/govbot.query.passages.schema.json`; default limit 10, max 5000) searches it: a question that is or contains a bill number some indexed bill has gets that bill's passages in order (`mode: identifier`; case and spaces ignored, zeros not: HB2 is not HB0002; inside a longer question only two or more letters or one capital count, not "A"/"I" opening it, so "a 30 day notice" is words, `bill_like`), anything else is ranked by BM25 (k1 1.2, b 0.75) with N, df and average length summed over every repo searched, and, where vectors exist, by meaning (cosine, scanned in 6 MB blocks), the top 1000 of each fused by RRF per bill (k 60, meaning weight 2), one passage per bill (`mode: hybrid`), shown as its best-fused passage (its identity line only when none of its passages ranked; the order is RRF's either way); meaning is used only when every repo searched has all its vectors (fusing a part ranked the bills that had them first: at 10% done, Illinois's top 15 were all early House bills), so unfinished vectors, no model or a model that fails to load give `mode: bm25` (also one passage per bill, with a caveat saying why), a repo with bills but no text a caveat, and a text file that couldn't be read is counted as `bills_unreadable` (not as no text) and named on stderr by the build. Rows are `state, session, id, bill, title, kind (passage|identity), section, text, redline, scores {bm25, dense, rrf}, citation` (`redline`: the text file's header says `Visual Markup Detected`, so struck and added words run together; read from the first 16 KB of the cited file, with a caveat); `coverage` gives each repo's index as ready, outdated (still searched), missing or unreadable (both skipped with a caveat; none readable is an error naming `govbot index bills`) and its `vectors` (done of docs). Each row's `citation.source_url` is the bill's official page (from its metadata.json); an asked-for state that isn't cloned is an error naming `govbot clone`. The MCP tool **`search_bill_text`** (`searchBillText` / `summarizePassages` in `actions/mcp/src/tools.ts`, tests in `src/search-bill-text.test.ts`, guidance in `instructions.ts`) runs it: read-only, it never starts indexing; when the text isn't indexed it gives the person the `govbot index bills --govbot-dir …` command and tells Claude to answer from `query` meanwhile. Tests: `tests/bill_text_*.rs`, `tests/index_bills_build.rs`, `tests/index_job.rs` and `tests/query_passages.rs` (mocks copied to a temp folder with real HB0002 text by `tests/common`; the shared mocks have none).

`govbot query catalog [--jurisdiction il,wy] [--session S] [--tags-dir W]` (`src/index/catalog.rs`, shape in `schemas/govbot.query.catalog.schema.json`) prints every bill as a compact row (`state, session, id, bill, title, chamber, introduced, latest_action, latest_action_desc, latest_action_class, sponsors, tags, tags_below_threshold, url, path`), uncapped (`--limit` is refused), as one line of JSON; it feeds the Desktop Explorer. Rows are cached per repo in `<govbot_data>/index/<repo>/bills/catalog.json`, keyed by sha256 of the full HEAD commit + every `govbot tag` file for the repo's sessions + which sessions a session pair shadows + `CATALOG_SCHEMA` (bump it when rows change; now 3); a cached row whose `url` isn't http(s) rebuilds the cache. `latest_action` is `scan::newest_action` (shared with `query bills`: full timestamps, last listed wins a tie) capped at today, and the cache lapses on `valid_until`, the first day a future-dated action becomes the latest. Topics use `query`'s `TagScores` reader: `tags` = clears the threshold, `tags_below_threshold` = scored and doesn't, neither = not checked; `jurisdictions[].topics` counts scored bills per session (with `file`, the tag file relative to the tags folder, so a screen can cite it; never the tagger's `metadata.model`, an absolute path of the computer that tagged) and a caveat names every session scored only in part. Repos without a HEAD (the mocks) are never cached. Both this and the votes index key on `index::files_commit`: HEAD, except that a clone whose files govbot writes itself (Windows, `.git/govbot-written`) is cached only while that marker names HEAD, and checked again after reading, so files from a write in progress or one that stopped partway are read but never saved or served from a saved copy (`tests/query_tag_snaps.rs` `an_interrupted_write_is_never_cached`). IL (12,809 bills): ~1.8 s to build on local disk, 0.15 s from the cache (`jurisdictions[].repos[].cache` says `hit`/`built`/`off`). **Votes index** (`src/index/votes.rs`): every roll call of a session, with the bill fields the votes query reads (id, identifier, title, subjects, jurisdiction name, citation), saved per repo and session in `<govbot_data>/index/<repo>/votes/<session>.json`, keyed by sha256 of the full HEAD commit + repo + session + `VOTES_SCHEMA` (bump it when what is saved changes; now 2); a bad file or a non-http(s) source link rebuilds it. `query votes`, its `--person` name pass and every query's coverage report read it (`--text` and repos without a HEAD read the repo as before); topic scores still come from the tag files at query time. IL 104th: 56 MB, a votes query 25-45 s -> ~1.5 s warm; `tests/query_tag_snaps.rs` checks the index answers exactly as a direct read. **`--person`** (`query votes`/`bills`, `resolve_person` in `src/query/mod.rs`): a name or a roster `ocd-person/...` id; when `<govbot_data>/roster/<code>.json` lists the person, every spelling it gives is tried with the audit's `resolve_spellings` (Illinois votes say "Simmons, Mike" for Mike Simmons-Gessesse), then each part of a hyphenated surname (same first initial, not another rostered person's surname, medium confidence at most). The votes summary says `person_match: {query, matched, method, confidence}` and `data_through` (newest roll call read, no filters); the Desktop bridge passes them as `person` and `catalog.modified`.

**Versions** (`VERSION`, `scripts/versions.py`, `actions/govbot/build.rs`): the CLI, Desktop and the MCP bundle are meant to share one version. `VERSION` holds MAJOR.MINOR; every manifest (`actions/govbot/Cargo.toml`, `apps/desktop/src-tauri/Cargo.toml`, `tauri.conf.json`, both `package.json`, `mcpb/manifest.json`, and their lock files) carries MAJOR.MINOR.0 in the repo, and `python3 scripts/versions.py check` fails when any of them leaves it (run by hand for now; the workflow step comes later) (`check --exact X.Y.Z [--cli govbot] [--mcpb govbot.mcpb]` is the release-job form; `set X.Y.Z` or `scripts/set-version.sh` stamps a release's patch into a checkout). `govbot --version` prints `govbot <version> (<sha7>, <date>)`: the version comes from `GOVBOT_VERSION` at build time, else `<Cargo version>+dev` (build metadata, so it never sorts below the plain version). Raising MAJOR.MINOR means changing `VERSION` and running `set X.Y.0`. The MCP server warns "update needed" when a standalone CLI's major.minor.patch is below its own (`coreOlder` in `actions/mcp/src/updates.ts`; nightly and `+dev` parts are ignored; a published `cli_min` can raise the bar; `package.json`'s `govbot.cliMin` is now only what the release workflow publishes as `cli_min`). `govbot update [--nightly] [--check]` (`src/update_check.rs`, `plan_update` in `main.rs`) compares the running version with the channel's latest before installing: "Already on X", "Updating X to Y", never an older one over a newer one; an unstamped `+dev` build installs as before. The default channel is the newest `v<major>.<minor>.<patch>` release (read from the `/releases/latest` redirect, no API quota; `desktop-v*` tags don't count) and falls back to the nightly, saying so, only when GitHub answers that there is no such release (a failed check is an error, not a fallback; once step 5 lands, the `v<n.n.n>` release also carries Desktop's files, so it is GitHub's latest); `--nightly` reads the stamp in the nightly's `govbot-mcp-version.json`. The install script takes `GOVBOT_TAG` for a release; `GOVBOT_UPDATE_BASE` points the checks at a test server; `GOVBOT_NIGHTLY_URL` (Windows CI) skips the check. Steps 1 to 4 of the plan are in (no workflow stamps the patch yet), so Desktop still numbers its releases from `tauri.conf.json` and the CLI reports `+dev`.

`govbot query bill --jurisdiction il --identifier "HB 304" [--session S]` (`src/query/bill.rs`, shape in `schemas/govbot.query.bill.schema.json`) prints one bill in full for the Desktop Explorer's bill panel: its `metadata.json` fields (links kept only if http(s) in any link key: `url`, `href`, `link`, `*_url` ...; a link-only entry with none left is dropped; versions, documents, sources, sponsorships, actions oldest first without the scraper's bookkeeping) plus `folder` and `citation`, and `votes` (roll calls oldest first, with counts, member votes and a citation to the jsonl line). It reads one folder (`scan::find_bill_folder`: the identifier with spaces removed; on a case-insensitive disk it re-reads under the identifier's own spelling), falling back to a scan only when no folder matches; the same number in several sessions is an error asking for `--session`. **AI summaries** (`src/summary.rs`): `govbot summarize` writes `<tags-dir>/country:us/state:<x>/sessions/<session>/summaries/summaries.json` (workspace, never a data repo; a map from bill folder name to headline, summary, source `text`|`abstract`, model, prompt_version, text_hash, chars_read, truncated, generated_at). `query bill` adds a `summary` object and `query bills` rows an `ai_summary` object built by `SummaryEntry::view`, which always carries the label "AI summary", `generated_by: "AI"`, `based_on` and a disclaimer; a damaged file gives `summary_error` (bill) or a caveat (bills), never a failure. Every surface (Desktop panel, MCP, anything new) shows it labelled and never as the bill's own text or abstract. **`govbot summarize`** (`src/summarize.rs`; flags `--jurisdiction --session --bill --tag --limit --all --force --dry-run --backend --max-chars --govbot-dir --tags-dir`) is the writer: it picks bills (`--bill`/`--tag`/`--limit`/`--all`, one of them required), reads `bill_content_*_extracted.txt` (newest by name) else the official abstract else nothing (a `no_text` entry, remembered), builds one prompt held to 17,000 characters in total (the bill gets what instructions and notes leave, at least 1,500; gemma3:4b answers nothing past ~21,000), reads the model's JSON back and drops it unless both fields are present and short and every number in it is in the source text, and skips a bill whose entry already has this `prompt_version` (bump `PROMPT_VERSION` when the prompt changes), model and `text_hash`. Models sit behind the `Backend` trait; only `FakeBackend` (`--backend fake`, first sentence of the text) exists, so the real runtime (Ollama, then embedded llama.cpp) is still to build.

**Dashboards** (`apps/desktop/DASHBOARDS.md` is the contract; Claude's rules are `apps/desktop/dashboards/GOVBOT_WAY.md`): a dashboard is a folder with `dashboard.json` (schema `schemas/govbot.dashboard.schema.json`) and a page that loads `govbot.js` (the bridge to the host; `apps/desktop/dashboards/sdk/`, tested by `apps/desktop/tests/govbot-sdk.test.mjs`) and `govbot.css`. `apps/desktop/dashboards/starter/` is the folder to copy. For You and Explore have manifests too (`apps/desktop/dashboards/builtin/`, compiled in; only they may name `legislation-*`), and every command those tabs call for data first passes `catalogs::reads` (the tab's manifest names the catalog, and the person hasn't removed it): a new data command for them must call it, and a new catalog they read goes in their manifest (DASHBOARDS.md section 1b). `govbot dash check <folder> [--catalogs FILE] [--json]` (`src/dash_check.rs`; fixtures in `tests/fixtures/dashboards/`; output shape `schemas/govbot.dash.check.schema.json`) is the pre-listing check. It evaluates `schemas/govbot.dashboard.schema.json` for the manifest (the schema is the one statement of those rules; a test keeps it inside the keywords the evaluator knows), uses the `catalogs/data.json` that `build.rs` embeds when no `--catalogs` is given, and embeds `govbot.js` with `include_str!`, so a dashboard's copy must match it and changing the SDK means re-copying it into the starter. The code scans read text and catch literal forms only (`location` is read as code with its scope, so a variable of your own called `location` inside a function is fine and a top-level `var location` is not; `.md`/`.txt` notes, favicons and dot-names are not read by the code scans, but `uses-webrtc` reads every file, hidden names and notes included, exactly as the host does (`webrtc_pass`); a script path starting with `/` is `absolute-path` (blocked on Windows); scripts are found by searching for `<script` itself, not through the tag reader, and a file with `<!--` or `-->` is lexed as both a classic script and a module; links and pipes are never opened; a folder over 20 MiB, 2000 files or 32 levels is `too-big`, counted exactly as the host counts it: every file, hidden and media included, by size on disk; `\u{00000052}`, `&#0000000082;` and octal escapes are decoded by both); the host's navigation guard and CSP are the real fence, so never describe the check as proof. **Ready-made dashboards** live in `dashboards/<id>/` (the example is `my-legislators-votes`); `dashboards/registry.json` lists them with every file's SHA-256 and is generated by `scripts/build_dash_registry.py` (`--check` is a `deploy-docs.yml` step; tests in `scripts/test_build_dash_registry.py`; schema `schemas/govbot.dashboards.registry.schema.json`; `dashboards/**` is `-text` in `.gitattributes` so hashes survive any checkout). The + tab's Browse and Add (`src-tauri/src/dash_registry.rs`, `src/dashboards/browse.ts`) download exactly those files (the list and hashes are built into the app; the files come from the commit the app was built from, never a branch) and the catalogs they require, and never replace a folder Govbot did not add or the person edited (`dashboards/.installed/<id>.json` records what Add wrote; the records folder and the dashboards folder must be real folders, a record is read only if it is a plain file under 256 KiB, and a temporary name is never written through a link); contract in `apps/desktop/DASHBOARDS.md` section 1c. A dashboard folder's `govbot.js`/`govbot.css` must equal the SDK's, so changing the SDK means re-copying it into the starter and into `dashboards/*/` and re-running the registry script.

**Windows install:** the nightly Windows asset is `govbot-windows-x86_64.zip`: `govbot.exe` plus the Visual C++ runtime DLLs it needs, shipped next to it (Microsoft's redistributable files, app-local; ONNX Runtime has no static-runtime build). `DirectML.dll` (also an ONNX Runtime import) is not shipped: every Windows 10/11 desktop has it, and Server Core, which lacks it, isn't a target. `scripts/windows-vc-runtime.sh` copies them and checks with `dumpbin` that nothing else is needed; the Desktop installer ships them too (`tauri.windows.conf.json`). `install-nightly.ps1` and `govbot update` (`src/self_update.rs`) unpack the zip, check the new govbot starts, then swap each file in. **The Windows check:** `.github/workflows/windows.yml` runs on every PR that touches the CLI, MCP server, Desktop, install scripts or its own files (not docs, screenshots or the generated locale table), on `windows-latest`. Its four jobs are named `Windows: ...` (CLI tests plus a govbot.exe smoke test that clones a small state through the `:` to `_` mapping and queries it; MCP server tests; Desktop build, tests, installer and the Visual C++ runtime check; install and update). A Windows change is verified only when those are green.

## When in Doubt

1. Check existing snapshots for expected behavior
2. Look at similar actions for patterns
3. Prefer explicit failure over silent corruption
4. Keep changes minimal and focused
5. Consider the data pipeline as a whole, not just isolated components
