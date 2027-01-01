# Govbot Desktop

The easy way to audit your politicians and connect govbot to Claude. The header has the tabs
**For You | Explore | one per installed dashboard | +** (installed dashboards are the folders in
`<folder>/dashboards/`, see `DASHBOARDS.md`; each tab has a small menu: Reload, Open folder, Check
sources, Remove; **+** creates or browses dashboards), a gear for **Settings**, and a "N running" jobs menu; everything is built around one folder
you choose (the bar under the header: **Change…**, **Show in Finder**).

1. **For You** (the Home tab): "Audit your Politicians". A scorecard per politician ("Overall involvement" as 1-5 dots and a
   level word, then attendance and each issue with its counts and dots) and a "(sources)" drawer that lists every item counted,
   linked to the official record and to the govbot data file. It also shows campaign money (FEC),
   federal executive orders and Chicago City Council. A journey panel shows the setup steps
   (data, rosters, tagging, audit) with counts and time left.
2. **Explore**: search and browse the bills you downloaded (map, list, bills, topics, people).
3. **Settings**: **You** at the top, the two core settings every screen reads: **Where you live**
   (an address lookup or a pick by hand; only the districts and Chicago ward are kept) and
   **Issues you care about** (Govbot's chips plus issues in your own words, then each issue's
   definition in words, its description and keywords or your own words and the version changed on
   this computer, with an **Improve tagging** button that hands the issue to Claude, see "Home:
   improve tagging quality"; it says what an issue is about, never a side), and **Forget me**
   (`src/settings/You.svelte`, `WhereEditor.svelte`, `IssuePicker.svelte`, `YourIssues.svelte`;
   the one copy in memory is `src/settings/you.svelte.ts`). For You shows them as one line with
   **Change**, which opens Settings > You. Then **Connect Claude** (one click for Claude Code or
   Claude Desktop) and **Data** (what Govbot has in the folder, one Download per state; the archive
   sits behind **Other versions**), plus a coming-soon "Contribute your computer". On a fresh
   install (no place chosen yet) Settings opens as four steps instead (`src/settings/Wizard.svelte`):
   1) where you live, 2) issues, 3) download your data (For You's own progress steps: the state,
   Congress, Chicago's council for a Chicago ward, campaign money, finding the bills on the issues),
   4) Connect Claude, optional. Back and Next, "Step 2 of 4", "Set up later" on the first step
   (remembered in `govbot-setup-later`); it ends on For You.

There is nothing else to install: no Node, no Rust, no terminal.

## How it works

The app is a small Tauri window around two programs it ships with:

| Program | From | Job |
|---|---|---|
| `govbot` | `actions/govbot` (Rust CLI) | Lists, downloads, updates and deletes data (`clone --list --json`, `clone`, `delete`); reads bills for the Explorer (`query catalog`, `query bill`); makes bill text searchable for Claude (`index bills`, `index status`) |
| `govbot-mcp` | `actions/mcp`, compiled by Bun into one file | The MCP server Claude runs; needs no Node |

On every launch the app copies both into `~/.govbot/bin/` (where `install-nightly.sh` puts
the CLI and where the MCP server already looks for it) and makes the data folder: `~/govbot-workspace`, the
MCP server's default workspace, until you choose another (below). It replaces copies it put there itself (recorded in
`~/.govbot/bin/.govbot-desktop-installed.json`) and, for the CLI, someone else's copy when the app's
release number is higher (`govbot --version`, numbers only; nightly and `+dev` parts are ignored; logged as
`replaced_older_cli`). An equal or newer one, or one that won't say its version, is kept and logged as
`kept_existing`; the app runs its bundled CLI for its own Data commands either way. The Home page ends with
About lines (the `versions` command, `src/aboutVersions.ts`): the app's version, and the `govbot` command's
version and whether it is the app's own. The app, the CLI and the Claude extension are one version
(`VERSION`, `scripts/versions.py`). Then:

- **Claude Code:** `claude mcp add govbot --scope user -e GOVBOT_WORKSPACE=… -e GOVBOT_BIN=… -- ~/.govbot/bin/govbot-mcp`.
  Status is `claude mcp get govbot`; Disconnect is `claude mcp remove --scope user govbot`. If replacing an existing entry fails, the old one is put back
  (`claude mcp add-json`).
- **Claude Desktop:** adds `mcpServers.govbot` to its `claude_desktop_config.json`
  (Mac: `~/Library/Application Support/Claude/`, Windows: `%APPDATA%\Claude\`, Linux, where
  only community builds exist: `~/.config/Claude/`), after saving a dated
  `claude_desktop_config.govbot-backup-*.json` next to it. Other servers and settings are kept;
  a config that isn't valid JSON is never overwritten. Its keys keep their order, a symlinked config is written
  through the link, and only the newest five backups are kept. Restart Claude Desktop afterwards.
- **Links to a bill:** `govbot://bill/<state>/<session>/<bill>` (for example `govbot://bill/il/104th/HB1369`)
  opens the bill panel; the panel's "Copy link" button makes one. The scheme is declared in
  `tauri.conf.json` (`plugins.deep-link`), so the .deb, .rpm, macOS bundle and Windows installer register
  it; an AppImage registers it at start (`register_all`), and a development build only when `GOVBOT_REGISTER_LINKS` is set. On Linux and Windows the OS
  starts a second copy for each link, and `tauri-plugin-single-instance` hands it to the running window.
  A link is read strictly (`src/explorer/deepLink.ts`), and if the state isn't downloaded the app asks
  before downloading it. Links don't work from `tauri dev` on macOS (needs an installed bundle).
- **Saved data catalogs** (`src/catalogs/`, `src-tauri/src/catalogs.rs`): Settings > Data lists every catalog of the
  dashboards' registry (`catalogs/data.json`, see `DASHBOARDS.md`) that is on this computer, with its size,
  freshness and the dashboards that use it, then the ones that can be added. Install, Update and Remove are
  jobs; Remove first names the dashboards that would lose it. `catalogs.rs` is the one module for both kinds
  of data: git and zip copies (legislation through the CLI, Chicago's council zip in `catalogs/chi_data.rs`)
  and live ones fetched only by Rust and saved with their fetch time and address (`catalogs/exec_orders.rs`,
  `catalogs/donors.rs`, `catalogs/elections.rs`). Its `query` is the dashboards' read API (`catalog_query`).
- **Data:** jurisdictions and their repos come from the repo's `catalog.json` (`history` repos are
  the archive; `session` and `live` repos are the current session). What's downloaded, and its
  size, comes from `govbot clone --list --json --govbot-dir ~/govbot-workspace/govbot_data`. The page
  asks twice: first with `--no-sizes` (instant), then in the background for sizes, because
  measuring walks every file and takes 30 s or more for big states.
  After a download finishes the app runs `govbot query catalog` once for that state, so the Explorer's
  bill list is already cached (about 15 s to build for Illinois, 0.5 s to read back).
  Downloads run `govbot clone <code>:current` or `<code>:archive`; Delete runs the same with
  `govbot delete`.
- **Making bills searchable** (`src-tauri/src/index_job.rs`, `src/searchIndex.ts`): Claude's
  `search_bill_text` reads an index of each state's bill text that `govbot index bills` builds:
  keywords first (minutes), then meaning (about an hour for a big state; ~700 MB of memory). The
  app runs it as its own process, never inside a download, at low priority (started through `nice -n 10`
  on Mac and Linux, a below-normal priority class on Windows): at launch and after every download, unless
  the person pressed **Stop** under the Data heading, which is remembered (`index_paused` in
  `~/.govbot/desktop-settings.json`) until **Resume**. A download during a build asks for one more
  run when it ends. Quitting the app or changing folder kills the job; that is safe, and the next
  run carries on. The line under the Data heading and each tile's "Searchable by Claude" /
  "Searchable by words; by meaning when finished (40%)" / "Not searchable yet" come from `govbot index status`
  (repos grouped by its `jurisdiction`) plus what only the app knows (it runs the job, it was
  paused, the job's latest line, a failure's last lines). A build started from a terminal is
  shown as running but has no Stop here. Events in the log: `index_started`, `index_finished`,
  `index_failed`, `index_stopped`.

Outside programs are always run with an argument list, never a shell string. The app finds
`claude` through the login shell's `PATH` on Mac and Linux, because apps opened from the Dock
or a menu don't get it; on Windows it also looks for `claude.exe`/`claude.cmd` in
`%USERPROFILE%\.local\bin` and `%APPDATA%\npm`. Windows runs them without flashing a console.

## Explorer

The header's **Explore** tab searches and browses the bills you downloaded, read from this
computer (it replaces the website's Explore Legislation page). Pick a jurisdiction, then
search by bill number, title or sponsor and filter by session, chamber, last action and
topic; columns sort, and a bill opens in a side panel with its status, sponsors, roll-call
votes, actions, text and sources. Each Data tile you've downloaded has an **Explore** button,
and a finished download offers one too.

- Rows come from `govbot query catalog --jurisdiction <code>` (cached per repo by the CLI:
  the first read of a big state takes a few seconds, later ones well under a second); the
  panel from `govbot query bill`. Filtering, search and sort run in the window
  (`src/explorer/explorer.ts`).
- With two or more downloaded, the picker's **All downloaded** searches every state at once
  (`src/explorer/search.ts`: same rules, results grouped by state under its flag (`flags.ts`, the site's flag files, shared with Home), newest first, capped with
  a per-state minimum so a small state isn't crowded out). **Export CSV** saves the rows
  you're looking at (`csv_export.rs`: the save dialog is opened there, not in the window, and the file is written only to the path it returns).
- **Recent** (a strip above the search, `RecentStrip.svelte`, `recent.ts`) lists what moved in
  the last 7, 30 or 90 days across everything you downloaded: bills that became law, passed a
  chamber, or are new (the newest 3 of each, up to 25 on request). A bill's kind comes from
  the newest action's Open States classifications (`latest_action_class` in the catalog row),
  or its wording when it has none, with the same rules as the bill panel's timeline
  (`billPanel.ts`). Catalogs are read once and kept by `catalogStore.ts`, shared with the
  all-states search; a state that can't be read is named and the rest still show.
- **First launch on Windows** (`src/starter.ts`): with nothing downloaded, the app downloads
  the current session of five places by itself, one at a time, so the Explorer has bills to
  show: Illinois, Wisconsin, Michigan, Minnesota and DC, with Ohio, Indiana, then Iowa standing
  in for one that has no current session (Minnesota, between sessions). A banner on every
  screen says what it's downloading. It runs once ever (`govbot-starter-downloaded` in the
  window's storage, set before the first download), so deleting them never brings them back.
- **Map** (the first tab, until you pick another) shades every state by how many bills you
  downloaded for it (the website's old heat map: steps from quantiles of the counts, a hatch
  for what isn't here; `src/explorer/map.ts`; the legend gives the fewest bills for each
  shade), with Congress, the territories and DC (too small to click, or not on the map) as
  buttons under it, each saying what it does ("Explore →" or "Download ↓"). **List**, the
  next tab, is the same as a table. A state opens its bills; one that isn't here opens Data, filtered
  to it. Counts come from `explorer_overview` (`overview.rs`), which reads the same cached
  catalog in Rust and sends the window only the counts; a state that can't be read is
  named and the others still show. Outlines: `src/explorer/us-states.json`, rebuilt by `scripts/make-us-states.mjs` from
  us-atlas 3.0.1 `states-10m.json` (ISC; a redistribution of the US Census Bureau's 2017
  cartographic boundary files, public domain), projected with d3's Albers USA (Alaska and
  Hawaii as the usual insets). The exact pinned install and run command is in the script's header. Puerto Rico and the territories are left out.
  (The first version of this file came from the site's old Explore Legislation map, #160,
  which didn't record how it was made.)
- **AI summary**: when `govbot summarize` has written a summary for the bill (it keeps them in
  your folder, beside the tag files), the bill panel shows it at the top, labelled "AI
  summary", with what it was based on, the model and the day, and a reminder that it can be
  wrong. It is never shown as the bill's own text or abstract. Nothing writes summaries yet
  from the window; this only displays them.
- **Topics** (`TopicsView.svelte`, counts in `topics.ts`) shows the downloaded bills by topic,
  each topic with its places; a place opens its bills with that topic filter on. Places whose
  bills were never sorted by topic are named, with a button that sorts them on this computer:
  `my_tag` with My Politicians' twelve built-in issues (`ISSUES` in `politicians/mine.ts`; the
  first time also downloads the ~90 MB matching model). The kept catalogs are then read again
  (`resetCatalogs`).
- **People** (the Map | List | Bills | Topics | People switch) lists who holds each seat, with party, district
  and the bills they sponsor in your download; a bill opens in the same panel, and the panel
  marks sponsors' party. It reads the roster `govbot roster --state <code>` saves in
  `<data folder>/roster/<code>.json` (Congress uses `us.json`). A data download fetches that roster afterwards (the
  only network use here; a failure is logged and never fails the download), and the list
  offers to try again if it's missing.
- `npm test` runs the Explorer's logic tests (`tests/*.test.mjs`, Node 22.18+, no framework).

## My Politicians

The setup behind Home (`src/politicians/`) shows what the person's own legislators did on the issues
they care about, read from data on this computer.

- **Setup**: state and districts (or an address lookup: the address goes once, on stdin, to
  `govbot locate --dry-run`, which asks the Census geocoder; only the district numbers are
  kept), then issues (the built-in chips, or words of the person's own), both chosen in
  Settings > You and handed to this component (`applySetup` in `src/settings/you.svelte.ts`;
  it is always mounted, so the work goes on while Settings shows its progress), then the data:
  - the state's current session and the rosters;
  - `govbot issues --define/--add` writes the definitions into the workspace's `govbot.yml`;
  - `govbot logs … | govbot tag` scores the state's bills (`my_tag`; the tag cache scores only
    what is new or changed, so the app never passes `--overwrite`;
    `src-tauri/src/politicians.rs`);
  - the dashboard opens. Congress follows in the background (`congress.svelte.ts`).
- **Dashboard**: `govbot audit` (`my_audit`) gives a card per politician and a feed, each item
  with its citation; a bill opens in the Explorer's panel. Each visit first runs
  `govbot issues --add` (`my_issues`): when the built-in definitions changed (`presets`), the
  bills are scored again while the last look stays up.
- **Kept answers** (`src-tauri/src/audit_cache.rs`): the audit, each chamber's ranking and each
  finished `my_tag` are kept in `~/.govbot/cache/audit/` with a stamp of everything they read
  (the ask; the govbot CLI and app version; each asked issue's block of `govbot.yml`; the commit of
  each downloaded repo of the places read, with govbot's `.git/govbot-written` marker on Windows;
  the rosters, the model and the asked issues' tag files; for the person's own audit, which
  executive terms have started or ended today). Only the job that counted keeps its answer, if
  the stamp didn't move while it ran; a caller that joined an older run counts once more.
  A visit or refresh with nothing changed shows the kept answer at once, with no progress list
  and an "Up to date · counted …" line (`my_audit` / `my_chamber_audit` with `keptOnly` answer the
  kept answer or ""); new data, an edited or tuned issue, another setup or a new govbot counts
  again, only for the answers that read it. The window and the web view share it; a visit while
  the same work runs still attaches to that job.
- **Stored**: localStorage `govbot-my-politicians` (state, districts, issues, the person's own
  issue words, which setup was scored) and `govbot-my-politicians-audit` (the last audit). No
  address, ever. Forget me (in Settings > You) clears both and the kept answers, stops running work (`my_cancel`), and takes
  the topics this tab added out of `govbot.yml` (`my_forget`, `govbot issues --remove`); topics that
  were there before stay. The tab remembers which topics it added in `govbot-my-politicians-added`.
  The tag files stay, and the confirmation says so.
- **Network**: the address lookup when asked; a roster for the state the person settles on;
  the downloads "Get the data" starts (on a later visit, Congress waits for its own button);
  the first `govbot tag` downloads its matching model (about 90 MB).
- A new setup and Forget me bump a generation number; audit, re-scoring and the Congress job
  check it after every await, so work for an older setup never writes or shows.

## Home: scorecards, sources, jobs, money, Chicago

- **Scorecards** (`src/home/Scorecard.svelte`, `scorecard.ts`): "Overall involvement" as dots and a level word,
  then attendance and each issue with its counts and 1-5 dots (levels in `scorecard.ts`), from `govbot audit`.
  Ranks ("1st of 80") are in the sources drawer. Involvement only, never merit or a stance. "(sources)" (`Sources.svelte`) opens every item counted.
- **Jobs and journey** (`src/jobs.ts`, `jobs.svelte.ts`, `JobsMenu.svelte`, `JourneyPanel.svelte`):
  every long command runs as a job from `src-tauri/src/jobs.rs`; the header menu lists them with
  Cancel and Retry, and the journey panel shows the current step.
- **Money** (`Money.svelte`, `catalogs/donors.rs`): FEC donors, one fetch at a time (the demo key allows
  about 10 calls an hour).
- **Chicago** (`catalogs/chi_data.rs`): a Chicago ward's alderperson is audited from the City Council's own
  records; its tags are written under `state:il/place:chicago`.

## Home: executive branch

`src/home/Executives.svelte` (logic in `executives.ts`) sits below the legislators' scorecards: the
elected executives of the person's address from `govbot audit`'s `executives` (President and Vice
President, the state's statewide officials, and for a Chicago ward the Mayor, City Clerk and City
Treasurer; roster in `govbot_data/roster/executive/`, fetched by `govbot roster`).

- **No involvement level**: they don't vote on bills, so there's nothing to compare; the card says
  "No rating" (`NO_RATING`, the scorecards' word) and the section says why once. Instead each issue row says what the records show: signed and vetoed
  bills (President, Governor), tied Senate votes that passed (Vice President), council matters
  introduced (Mayor, City Clerk), and the President's executive orders on the issue (the same
  `exec_orders` answer as the section below, one call between them via `loadOrders`).
- **Show its work**: each row opens the (sources) drawer at that issue with every item, its
  official record and data file; the card links where the name comes from (Open States,
  congress-legislators, or the office's own page with the day it was checked).
- Offices the data records nothing for (Lt. Governor, Attorney General, ...) get one line each under
  "Also in office", never an empty card.

## Home: executive orders

`src/home/ExecOrders.svelte` lists the newest federal executive orders that touch the person's
issues (`exec_orders`, `src-tauri/src/catalogs/exec_orders.rs`).

- **Source**: the Federal Register API (public domain, no key), the 200 newest executive orders.
- **Matching**: the built-in issue keywords from `govbot issues --list`, matched with `govbot tag`'s
  rules: keywords in each order's title and abstract (the abstract is usually empty), exclude words
  in the title alone. Issues of the person's own have no keywords, so they are "not checked yet",
  never "none matched".
- **Show its work**: each order links its Federal Register page and PDF (only https links on
  federalregister.gov and govinfo.gov are passed on). The "(sources)" drawer shows the query, the
  rule, the date range read and every order counted.
- **Network and storage**: one request (about 100 KB) when the copy in
  `govbot_data/exec_orders/federal.json` is more than 6 hours old, or on "Check again". If the
  Federal Register can't be reached or answers with no orders, the last copy is shown and the page
  says so; a copy that can't be saved is still shown, with a note.

## Home: improve tagging quality

"How your issues are found" (`src/home/ImproveTagging.svelte`) has an "Improve tagging quality" button per
issue. It puts a request on the clipboard for Claude Desktop or Claude Code (`src/home/improveTagging.ts`):
the issue, the state, its current definition (built-in keywords from `govbot issues --list`, or the
person's own words) and the govbot MCP tools to use in order: `sample_topic_bills`, then
`preview_topic_definition` (the proposal on the same train bills: counts, bills added and dropped,
each keyword's count), then `measure_topic_definition` (held-out bills, precision and recall before and after), then
`save_topic_definition` only after the person says yes. The request says an issue is about a topic,
never a side, and to use only the Govbot tools: no Python or other script, which the person's
computer may not have (the tools give every count). The app changes nothing itself; a saved change is undone from Claude (`action: "undo"`).

**With Claude Code connected** (`improve_available`: `claude` is on the PATH and `~/.claude.json` has
this app's govbot entry) the same button (also in Settings > You and on each scorecard) runs Claude
Code in the background instead (`src-tauri/src/improve_run.rs`): `claude -p` with
`--output-format stream-json`, the prompt on stdin, `--tools ""` (no Bash, files or web),
`--strict-mcp-config` with only this app's govbot server, `--allowedTools` limited to
`sample_topic_bills`, `preview_topic_definition` and `measure_topic_definition`, the writing tools in `--disallowedTools`,
`--permission-mode dontAsk`, `--setting-sources ""`, `--restricted`, no session saved, its own working
folder (`~/.govbot/run/improve`), an allowlisted environment (no `GH_TOKEN` or web view token), a
$5 spending stop and a 45-minute limit. It can't save: the stream's tool calls become progress lines
in `ImproveRun.svelte` (events `improve`, store `improveRuns.svelte.ts`, words in `improveRun.ts`),
and the proposal is the definition Claude last measured with its judgements, with the tool's numbers
(bills matched before and after, precision and recall, the bills that change). **Apply** writes it with
`govbot issues --replace <slug> --with <file> --evidence <file>`; **Discard** forgets it. One run per
issue and place; each is a job (`improve:<slug>:<state>`) in the "N running" menu, and Stop kills
Claude Code's process group. Quitting the app (or stopping the headless server with Ctrl-C or SIGTERM) stops every
run the same way (`stop_all`); on Windows a run whose Claude Code already died, or an app killed outright,
can leave children behind (no Job Object yet). Apply's files go in a new random 0700 folder under
`~/.govbot/run/improve/`, written with `create_new`. The raw stream of the last run is in
`~/.govbot/logs/improve-<slug>-<state>.jsonl`. When it fails (not signed in, out of usage, a crash)
the panel says so and offers "Copy the request for Claude instead" (the clipboard flow above).

## Dashboards: Create your own with Claude

**Create your own** (`src/dashboards/CreateWithClaude.svelte`, words and ids in `create.ts`,
tested in `tests/dashboards.test.mjs`) takes a name and what the person wants to see. It sits in the
+ panel (`AddDashboard.svelte`). Each dashboard tab has `DraftBadge` beside it, and the page
re-reads the tab list and reloads a dashboard's tab on `dashboard-changed`.

- **Build with Claude Code** (`dashboard_build_with_claude_code`, `src-tauri/src/dashboards.rs`)
  makes `<folder>/dashboards/<id>/` from the starter (`dashboards/starter/`, baked in by
  `src-tauri/build.rs`) and `dashboards/.build/<id>/` beside it with `GOVBOT_WAY.md`,
  `DASHBOARDS.md`, `REQUEST.md` (their words, and how to run `govbot dash check`) and an
  `mcp.json` with only the govbot server, then opens a terminal in the dashboard running `claude`
  with a fixed prompt that points at REQUEST.md. Their words never go on a command line. Claude
  Code reads no project files of its own there (`claude_args` in `dashboards.rs`, and
  DASHBOARDS.md section 5), and a workspace with `CLAUDE.md`, `AGENTS.md`, `.claude/` or
  `.mcp.json` above the folder or in `dashboards/.build/`, or with a folder on the way Govbot
  can't list, is refused, because other agents and other people's repos can
  put files there. Claude Code is looked up before the folder is made, and the folders are
  removed again if the terminal doesn't open. The terminal: Mac
  Terminal (`open -a Terminal` on a `.command` script, no Automation prompt), Linux
  `x-terminal-emulator` (then gnome-terminal, konsole, xfce4-terminal, xterm), Windows a new
  PowerShell console (Windows Terminal where it is the default). The scripts live in
  `~/.govbot/run/` and delete themselves as they start; the PowerShell one starts with a byte-order mark so 5.1 reads non-ASCII paths.
  When `claude` exits, the window waits for Enter and closes.
- **Copy prompt for Claude Desktop** puts a request on the clipboard that tells Claude to use the
  govbot MCP dashboard tools (`actions/mcp/src/dashboards.ts`).

A dashboard tab reloads when its files change: a watch polls the folder's `dashboards/` twice a
second and emits `dashboard-changed { id }` once a folder has settled (`src/dashboards/watch.ts`
listens). `DraftBadge.svelte` shows **Draft** until `govbot dash check <folder> --json` passes
with no errors (`dashboard_check`), checking again on each change; pressing it shows why.

## Connect states

Each Claude client is always in exactly one state (`ClientState` in
`src-tauri/src/connect.rs`; the window's `view()` in `src/routes/+page.svelte` has a case for
every one, and `npm run check` fails if a new state isn't handled). Every state change, warning,
error and connect/disconnect is appended to `~/.govbot/logs/desktop.log` as one JSON line, so a
situation the app doesn't handle yet is still on record.

| State | How it's detected | Card shows | Actions |
|---|---|---|---|
| `not_installed` | Code: no `claude` on the login PATH. Desktop: no `Claude.app` (Mac), no `%LOCALAPPDATA%\AnthropicClaude`, no Microsoft Store package (`%LOCALAPPDATA%\Packages\Claude_*`) and no settings folder (Windows), no settings folder (Linux) | Not installed | Get Claude ↗ |
| `not_connected` | No `govbot` server in Claude Code's user config (`~/.claude.json`) / Claude Desktop's `mcpServers` | Not connected | Connect |
| `connected` | Our entry (command = `~/.govbot/bin/govbot-mcp`), program present; Code: `claude mcp get` says `✔ Connected` | Connected | Disconnect |
| `connected_via_extension` | Desktop only: the govbot `.mcpb` extension is installed and turned on | Connected (manage it in Claude's settings; it has its own folder setting the app can't change) | none |
| `needs_restart` | Desktop only: we wrote the entry after the running Claude Desktop started | Restart Claude | Disconnect |
| `other_folder` | Our entry, program present, but its `GOVBOT_WORKSPACE` (none means `~/govbot-workspace`) isn't the chosen folder | Other folder ("Claude is reading ~/old, not the folder above") | Use this folder (rewrites our entry, same safety rules as Connect), Disconnect |
| `failing` | Our entry, but the program is missing, or `claude mcp get` says `✘ Failed to connect` (its `Issue:` is shown) | Not working | Repair, Disconnect |
| `other_setup` | A `govbot` entry this app didn't write (a manual or development setup) | Set up elsewhere | Use this app's Govbot (replaces it) |
| `error` | The state can't be read: a config that isn't JSON, `claude` failing to run | Can't tell | Check again |

Warnings (shown on the card and logged, but not states of their own):

- Claude Code: govbot also set up in a project's local scope (that copy wins there).
- Claude Code: the health check timed out, or printed a status we don't recognize.
- Claude Desktop: govbot both as an extension and in the config (its tools appear twice).
- Claude Desktop: the govbot extension is installed but turned off.

Known gaps, not detected: Claude Code project-scope `.mcp.json` files (they live in each
project), and whether Claude Desktop really loaded the server (`needs_restart` is inferred, and only on
Mac; on Windows and Linux a fresh connect shows `connected` and the message says to reopen Claude).

## Develop

Needs Rust, Bun and Node (on Linux also WebKitGTK: `libwebkit2gtk-4.1-dev`; on Windows run
the sidecar script from Git Bash).

```sh
cd apps/desktop
npm install
sh scripts/build-sidecars.sh      # builds src-tauri/binaries/govbot-<triple>, govbot-mcp-<triple>
npm run tauri dev                 # live-reloading window (Windows: add -- --config src-tauri/tauri.windows-dev.conf.json)
npm run check                     # svelte-check
(cd src-tauri && cargo test)      # backend tests, in a throwaway HOME
npm run tauri build               # Govbot.app + .dmg in src-tauri/target/release/bundle/
```

To try it without touching your real Claude settings, start it with another home folder:
`HOME=/tmp/govbot-try src-tauri/target/release/bundle/macos/Govbot.app/Contents/MacOS/govbot-desktop`.

The mascot is a plain crop of the middle robot in `assets/govbot-mascot.jpeg`:
`assets/govbot.png` (on its paper) and `assets/govbot-clear.png` (paper made transparent by
`scripts/mascot-transparent.py`, used in the window so it sits on the page colour).

The app icon is the same robot alone on transparency (no paper, shadow or signature), filling
the square, so it sits on the taskbar or Dock like other apps: `assets/govbot-icon.png`, cut from
Erin Grumieaux's scan by `python3 scripts/build_govbot_art.py` (repo root). Then
`npx tauri icon assets/govbot-icon.png` makes `src-tauri/icons/` (delete the `android/` and `ios/`
folders it also writes).

The UI reuses the site's design system (`docs/src/dashboard/assets/govbot.css`) and flags;
it opens in the light theme, and the header's Theme menu switches to the dark theme or Match
system (saved in `localStorage["govbot-theme"]`). The look is one flat page colour, panes that
lift off it with a soft shadow, and frosted glass for anything floating over content (the
header menu, and the header itself once you scroll). Those surfaces are the `--app-*` tokens at
the top of the page's styles, so a future theme only overrides tokens.

## Web view

The whole app in a web browser, backed by the same Rust commands (`src-tauri/src/web.rs`).
**Off by default.** Settings > Web view turns it on (remembered as `web_view` in
`~/.govbot/desktop-settings.json`) and shows the address with a Copy button; or launch with
`govbot-desktop --serve [--port 4317] [--host 127.0.0.1] [--allow-host NAME]`. `--serve --headless` runs it with no
window at all (no GTK main loop), for a server or container. Environment works as well as flags:
`GOVBOT_WEB_PORT`, `GOVBOT_WEB_HOST`, `GOVBOT_WEB_ALLOWED_HOSTS` (comma-separated), `GOVBOT_WEB_TOKEN` (optional: require this token, 16+ characters) and, headless only, `GOVBOT_WORKSPACE` (the data folder).

- It listens on 127.0.0.1 unless `--host`/`GOVBOT_WEB_HOST` names another address: the computer's
  LAN address, `0.0.0.0` (every IPv4 interface only) or `::` (IPv6, and IPv4 too where the system
  allows dual-stack, the Linux and macOS default); then anyone on that network can use the app
  while it's on, and Settings says so. The address is plain `http://HOST:PORT/`: no token,
  unless `GOVBOT_WEB_TOKEN` is set (for a container), when the URL carries `?token=...` once and
  every API call must send it (`X-Govbot-Token`, else 401). Always: the Host header must be an IP
  (bracketed for IPv6), `localhost` or a name given with `--allow-host` (e.g. a local DNS name such
  as `govbot.internal`; the URL shown then uses it), with the right port (none means 80); any
  other name, as in DNS rebinding, is refused; an API call from another
  site (Origin / `Sec-Fetch-Site`) is refused, command calls must be `application/json`, and
  everything sent has the saved FEC key taken out.
- One list of commands (`commands!` in `lib.rs`) makes both Tauri's handler and the web dispatch
  (`POST /api/invoke/<command>`); events (`job`, `govbot-progress`, `index-*`) reach the browser
  over Server-Sent Events (`/api/events`). The frontend calls everything through
  `src/transport.ts`, which picks Tauri or HTTP.
- Desktop only: Export CSV's save dialog (the browser downloads the file instead), the Web view
  switch itself, updates, govbot:// links and the window controls. The folder picker becomes a
  typed path, and Show in folder shows the path.
- Dashboards: the tab bar, the + panel (browse, add, remove, catalogs) and their data commands
  work in the browser, and `dashboard-changed` reaches it too. Desktop only for now: a dashboard's
  own page (it loads from the `govbot-dash://` scheme into a sandboxed frame, which only the
  window serves; the tab says so) and Build with Claude Code (it opens a terminal on the computer
  running the app; Copy prompt still works).

### Next: Docker

Not built yet. A Dockerfile would need: a Debian/Ubuntu base with the WebKitGTK and GTK runtime
libraries the binary links to (`libwebkit2gtk-4.1-0`, `libgtk-3-0`,
`ca-certificates`, `git`), though no display server; `govbot-desktop` plus the `govbot` and
`govbot-mcp` sidecars beside it; a volume for the data folder (`GOVBOT_WORKSPACE=/data`) and one
for `~/.govbot` (settings, FEC key); `EXPOSE 4317` with `GOVBOT_WEB_HOST=0.0.0.0` (the container's
own network is the boundary) and a fixed `GOVBOT_WEB_TOKEN` from a secret; and an init process
(`docker run --init` or tini) so the background index job is reaped and stopped with it.
Command: `govbot-desktop --serve --headless`.

## Updates

The app keeps itself up to date with Tauri's updater (`src/updates.svelte.ts`,
`plugins.updater` in `src-tauri/tauri.conf.json`):

1. On launch and every 6 hours it fetches
   `https://github.com/chihacknight/govbot/releases/latest/download/latest.json`.
   The header's "Check for updates · v0.2.0" button checks on demand.
2. When that names a newer version, the app downloads it in the background. The updater only
   accepts a file signed by the updater key: its public half is in `tauri.conf.json`, so a
   tampered or foreign download is refused ("The signature verification failed").
3. The "Check for updates" button in the header turns into **Restart to update**. Restarting installs it
   and opens the new version, whose first
   launch copies its own `govbot` CLI and MCP server into `~/.govbot/bin`, so Claude gets
   them too. Data and Claude connections are untouched.
4. Anything that fails leaves the current version running and is logged to
   `~/.govbot/logs/desktop.log` (`update_found`, `update_ready`, `update_installed`,
   `update_*_failed`). A failed download or install shows a link to the download page; an
   offline check stays silent.

What each install type updates: Mac `.app` and Linux AppImage update
in place; on Windows the updater runs the new NSIS installer quietly (`installMode: passive`,
per-user, so no admin prompt). A Linux `.deb` installed system-wide may not be writable by the app; then the
banner links to the download page.

**Releasing a version:** nothing to do. Every merge to main that changes the app (anything
under `apps/desktop/` except Markdown and `screenshots/`) builds every platform, signs the
update files (`*.app.tar.gz`, `-setup.exe`, `.AppImage`, `.deb`, each with a `.sig`), writes `latest.json`
(`scripts/latest-json.py`), tags the merge commit `desktop-v<version>` and publishes it all as
the repo's latest release, with the merged PRs as release notes. The version is MAJOR.MINOR from
`src-tauri/tauri.conf.json` plus the next patch number after the newest release (0.1.1, 0.1.2 …),
stamped into the build; raise MAJOR.MINOR there for a bigger release. Installed apps see a new
release within 6 hours, or at their next launch.

**The signing key:** the private half is the `TAURI_SIGNING_PRIVATE_KEY` repo secret (with
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, empty), and a copy should live in the team's password
manager. Lose it and installed apps can never update again (people would have to reinstall
by hand); leak it and someone could ship an update. To rotate, ship one last release signed
with the old key whose `tauri.conf.json` carries the new public key.

## Release

`.github/workflows/desktop-release.yml` builds every PR that changes what the app ships on Linux, and
main and `workflow_dispatch` for Apple Silicon Macs (`.dmg`), Windows (x64, an NSIS installer
with the Visual C++ runtime DLLs next to the app) and Linux (`.AppImage`, `.deb`). The Windows
app is also built, tested and checked by `windows.yml` on every PR that touches it (not docs,
screenshots or the generated locale table). The Windows installer is
unsigned for now, so SmartScreen warns on the first run. Every merge to main that changes the app publishes them as the repo's latest release
under fixed names (`Govbot-mac-arm64.dmg`, `Govbot-windows-x64-setup.exe`,
`Govbot-linux-x64.AppImage`, `Govbot-linux-x64.deb`), which
the website's download page (`docs/src/download/index.md`) links through
`releases/latest/download/<name>`. Mac builds are signed and notarized when the Apple secrets
listed in the workflow are set.

Next: signing the Windows installer (so SmartScreen stops warning), and the volunteer "Helper" screen (see the plan in the
PR description).

## The folder

The whole app points at one folder (the workspace). Data is downloaded to `<folder>/govbot_data`,
and Connect passes the same folder to Claude as `GOVBOT_WORKSPACE`. **Change…** opens the system
folder picker (`tauri-plugin-dialog`, permission `dialog:allow-open` only); **Show in Finder** (File Explorer on Windows) uses the
opener plugin. Windows shows the folder's full path, not `~`. The choice is saved in `~/.govbot/desktop-settings.json` as `{ "workspace": "/abs/path" }`
(`src-tauri/src/folder.rs`). The app only writes to the chosen folder and `~/.govbot`.

- A picked folder must be an absolute path, a folder (made if missing), writable, not a drive root
  and not inside `~/.govbot`. Its real path is saved.
- A missing, unreadable or invalid settings file, or a saved folder that is gone (an unplugged drive),
  never stops the app: it uses `~/govbot-workspace`, says why in the folder bar, and logs
  `workspace_setting_ignored` once.
- Changing folders moves and copies nothing. The Data section re-reads the new folder (`govbot clone
  --list --json` against it), so a folder that already holds govbot data shows it at once. The
  log gets `workspace_changed` with the path only.
- Claude follows the folder only when you say so: Connect writes the chosen folder, and a Claude client
  this app connected to another folder shows `other_folder` (below).
