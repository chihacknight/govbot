[![Validate Snapshots](https://github.com/chihacknight/govbot/actions/workflows/validate-snapshots.yml/badge.svg)](https://github.com/chihacknight/govbot/actions/workflows/validate-snapshots.yml)

**Project overview and demo**  
[![Govbot presentation video](https://img.youtube.com/vi/IFnE1oeUIXo/maxresdefault.jpg)](https://youtu.be/IFnE1oeUIXo)

# 🏛️ Govbot

Govbot is an open-source project of Chi Hack Night that turns every U.S. legislature's activity into open data anyone can clone, query and build on. [Know Your Ballot](https://knowyourballot.getgovbot.org/) is a free, nonpartisan voter guide built on Govbot.

**Website:** [getgovbot.org](https://getgovbot.org/) · **Data:** [govbot-data on GitHub](https://github.com/orgs/govbot-data/repositories) · **Guide for AI assistants:** [llms.txt](https://getgovbot.org/llms.txt)

**Every U.S. legislature, as data you can clone.** `govbot` is a terminal-native toolkit that turns government updates into git repositories you can analyze, query, and build on — no scraper to maintain, no data platform to pay for.

- 📥 **Clone the legislation of [56 jurisdictions](https://github.com/orgs/govbot-data/repositories) in under a minute** — every dataset is just a git repo.
- 🔒 **Tag and summarize bills with private, local models** — optimized to run for free on GitHub Actions. No API keys, no per-token bill.
- 🔎 **Analyze it your way** — stream it as JSON Lines through Unix pipes, or load it into DuckDB for SQL across every state at once.

### By the numbers

| | |
|---|---|
| **56** | jurisdictions covered — all 50 states + Federal + DC + 4 territories |
| **19,186** | distinct federal bills in the 119th Congress (as of Sept 30, 2026), and counting |
| **< 1 min** | to clone every dataset |
| **$0** | cost to tag bills — models run locally on free CI |

## Table of Contents

- [Example Projects](#example-projects)
- [Quick Start](#quick-start)
- [Legislation Data Catalogs](#data-catalogs)
  - [Data Structure](#data-structure)
  - [Govbot Desktop](#govbot-desktop)
  - [Read it from an AI assistant (no install)](#read-it-from-an-ai-assistant-no-install)
- [License](#license)
- [Accessibility](#accessibility)
- [Contribute](#contribute)

## Example Projects

Point govbot at a topic and it publishes a live feed for it. Two running today:

- [**Transportation Legislation** Bluesky bot](https://bsky.app/profile/govbottransport.bsky.social) — transportation bills across all jurisdictions, posted as they move.
- [**Data Center & AI Legislation** Bluesky bot](https://bsky.app/profile/govbotaidatacenter.bsky.social) — tracks AI and data-center bills nationwide.

## Quick Start

### 1. Install

```bash
sh -c "$(curl -fsSL https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh)"
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.ps1 | iex
```

It installs `govbot.exe` with four DLLs next to it (`vcruntime140.dll`, `vcruntime140_1.dll`, `msvcp140.dll`, `msvcp140_1.dll`). They are Microsoft's Visual C++ redistributable files, shipped with govbot so nothing has to be installed first. govbot needs Windows 10 (1903 or later) or Windows 11. It also uses `DirectML.dll`, which every Windows 10/11 desktop has, so Windows Server Core isn't supported.

### 2. Set up your project

```bash
govbot
```

Running `govbot` with no config file launches an interactive setup wizard that:
1. Asks what data sources you want (all 56 jurisdictions or specific ones)
2. Guides you through creating tags for topics you care about
3. Creates `govbot.yml`, `.gitignore`, and a GitHub Actions workflow

### 3. Run the pipeline

```bash
govbot
```

With a `govbot.yml` in your directory, running `govbot` executes the full pipeline:
1. Clones/updates legislation repositories
2. Tags bills based on your tag definitions
3. Generates RSS feeds in the `docs/` directory

### Other Commands

```bash
govbot clone all           # download all state legislation datasets
govbot clone il ca ny      # download specific states
govbot logs                # stream legislative activity as JSON Lines
govbot logs | govbot tag   # process and tag data
govbot build               # generate RSS feeds
govbot load                # load bill metadata into DuckDB
govbot delete all          # remove all downloaded data
govbot update              # update govbot to the latest release (says what it found; never downgrades)
govbot update --nightly    # the rolling nightly build instead
govbot update --check      # only say what an update would do
govbot --help              # see all commands and options
```

<a id="data-catalogs"></a>

# 🏛️ Govbot Legislation Data Catalogs

Formatted legislation data for all 56 jurisdictions is published as plain files in three GitHub organisations:

- **[govbot-data](https://github.com/govbot-data)**: live sessions, one repo per legislative session (for example `govbot-data/il-104th`). Its front page shows which states we're scraping now and when the others start.
- **[govbot-archive](https://github.com/orgs/govbot-archive/repositories)**: finished sessions, one repo per session (for example `govbot-archive/wy-2026`).
- **[govbot-history](https://github.com/orgs/govbot-history/repositories)**: the older repos, one per jurisdiction with full git history (for example `govbot-history/il-legislation-data`), kept for the record. Sessions that never got their own repo are read from here.

**What's complete and what's missing, state by state:** the [Catalog](https://getgovbot.org/catalog/). [catalog.json](catalog.json) lists the repos for scripts, and `govbot clone` downloads a jurisdiction's repos.

- All 50 US states
- Federal (USA)
- DC, Puerto Rico, Guam, US Virgin Islands, Northern Mariana Islands

**Just want a spreadsheet?** [Download → Download the data](https://getgovbot.org/download/#data) has every bill as CSV (all at once or one state at a time) plus JSON and a `manifest.json` for scripts — licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), see [LICENSE-DATA](LICENSE-DATA).

### Data Structure

Each session has its own repo. The root of that repo IS the dataset — no wrapper folders:

```
{code}-{session}/                          # e.g. il-104th, usa-119
├── README.md                              # What's in this repo, known gaps, how to get the originals
├── country:us/
│   └── state:{code}/                      # state:usa (federal), state:il, state:tx, etc.
│       └── sessions/{session_id}/
│           └── bills/{bill_id}/
│               ├── metadata.json          # Bill metadata: every version with its link, + _processing timestamps
│               ├── action_logs.jsonl      # Every action, one per line, append-only
│               ├── vote_event_logs.jsonl  # Every roll call and how each legislator voted (bills with votes), one per line, append-only
│               └── substance.jsonl        # What the bill says, piece by piece, each with where it came from
└── .windycivi/                            # Pipeline metadata (committed & reused)
    ├── sessions.json                      # Session id -> name/dates
    ├── bill_session_mapping.json          # Bill-to-session mappings
    ├── latest_timestamp_seen.txt          # Incremental-processing cursor
    └── errors/                            # Text-extraction failures, missing-session bills, orphan tracking
```

**The originals.** We keep the files the jurisdiction's site lists as versions of each session's bills (mostly bill texts; some lists also hold amendments, committee reports, vote records or letters), as the jurisdiction sent them (PDFs, XML and web pages), but not on `main`: they're in `refs/govbot/files`, at the same paths, so a normal clone stays small. One file: `https://raw.githubusercontent.com/govbot-data/{repo}/refs/govbot/files/{path}`. All of them: `git fetch --depth 1 origin refs/govbot/files:refs/govbot/files`. Each repo's README explains this. (The govbot-archive and govbot-history repos keep them on `main`, in each bill's `files/` folder.) Other documents a bill only links to aren't saved yet.

Federal and state jurisdictions share one path pattern (`state:usa` for federal), so downstream tooling doesn't need special-casing.

See [`actions/format/docs/DATA_STRUCTURES.md`](actions/format/docs/DATA_STRUCTURES.md) for the full schema reference (bill metadata, logs, events, error tracking).

### Govbot Desktop

**Govbot Desktop** is a free app for Mac, Windows and Linux. Pick a state and download its
current session, then connect Claude Code or Claude Desktop with one click and ask about
bills, votes and legislators, answered from data on your own computer with a citation for
every claim. Nothing else to install. Download page:
<https://getgovbot.org/download/>
(source: [`apps/desktop`](apps/desktop)).

### Read it from an AI assistant (no install)

You don't need the CLI to explore the catalogs. Two files let any AI assistant
(Claude, ChatGPT, etc.) read the data directly from GitHub — great from a phone:

- [`llms.txt`](llms.txt) — a plain-language guide an AI reads first: the filing
  rule that turns a jurisdiction + bill number into a fetchable URL, the bill
  fields, discovery recipes, and guardrails (cite official sources, read the
  timeline, don't invent bills).
- [`catalog.json`](catalog.json) — a machine-readable directory of every
  jurisdiction data repo plus the bill path pattern.

**Try it:** paste this into Claude or ChatGPT on your phone —

> Read this guide, then follow it to answer my question:
> https://raw.githubusercontent.com/chihacknight/govbot/main/llms.txt
>
> Question: What's the status of Wyoming HB0001 in the 2025 session, who
> sponsored it, and what's the official source link?

This lookup-by-reading path is best for **specific** questions ("what is IL
SB0813", "what did this sponsor introduce"). For big cross-state number-crunching,
use the CLI + DuckDB above.

## License

The code in this repository is [MIT](LICENSE) licensed. The bill data Govbot publishes for download is [CC BY 4.0](LICENSE-DATA): credit "Govbot (Chi Hack Night)".

## Accessibility

[ACCESSIBILITY.md](ACCESSIBILITY.md) says what the Govbot site does for accessibility, what it doesn't yet, and how to report a barrier: email chn.govbot@gmail.com or use the "Accessibility barrier" issue form.

## Contribute

### Folder Structure

This repo is a monorepo, with `actions` being self contained. `actions` as a name is because it's what Github expects.

### Requirements For Each Action

- Be a runnable as basic scripts in python, bash, rust, or typescript which can run as shell scripts with args.
- Have an `action.yml` file to run as a runner, most likely in GitHub Actions.
- Have a `schemas` folder that uses JSON schema to define types.
  - This allow other actions to import your schema for validation.
- Have `__snapshots__` that contain real file/folder outputs. This serves two purposes: (1) they show expected results and (2) they can be directly used as inputs for downstream snapshot tests.
  - Each action manages its own snapshot rendering through a render_snapshots.sh script.
  - Validation occurs via .github/validate-snapshots.yml for each specific module.
