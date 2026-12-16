# govbot MCP

Ask Claude Desktop about your representatives, using government data cloned to your
own computer.

> **Who are my reps, and how do they align to my values?**

This is a thin adapter over the `govbot` command-line tool, which ships inside the extension. It owns no database and
no data model — every answer comes from `govbot`, so anything Claude tells you can
be reproduced from a terminal in the same folder.

## What it does

1. Creates a **workspace** — a folder you own, holding your configuration and the
   data cloned so far. It is a git repository from the start, so you can publish it.
2. **Clones** legislation for the jurisdictions you care about, from public git
   repositories. No account, no API key, and no record of what you look up.
3. **Saves what you care about** as topic definitions in plain YAML you can edit.
4. **Tags** bills against those topics with an AI model that runs on your machine.
5. **Answers questions** with citations back to a repository, commit, and file path.
6. **Searches what bills say** (`search_bill_text`): the best passages of the bills' full
   text for a question, found by their words and their meaning, each with its citation and
   official page. The text has to be indexed on this computer first, a separate step:
   `govbot index bills` (minutes for the keyword index, about an hour per large state for
   the meaning index; stop and rerun it any time). Until then the tool says so and gives
   the command.
7. **Builds dashboards** for Govbot Desktop in `<workspace>/dashboards/<id>/`, following
   `apps/desktop/dashboards/GOVBOT_WAY.md` and the contract in `apps/desktop/DASHBOARDS.md`
   (`dashboard_guide`, `list_catalogs`, `create_dashboard`, `write_dashboard_file`,
   `check_dashboard`). Writes stay inside the dashboard's folder: no absolute paths, `..`,
   backslashes, links, hidden or Windows-reserved names, non-ASCII names, Markdown (so never a
   `CLAUDE.md` or other file a coding agent reads as instructions), no `package.json` or other
   file build tools run code from, only text file types, 1 MB a file and 10 MB and 500 files a
   dashboard (`src/dashboards.ts`). The guide, contract, catalog registry and starter
   are baked into the server by `scripts/embed-dashboard-files.mjs`; rerun it after changing
   any of them (a test fails until you do).

## Requirements

Claude Desktop on a Mac (Apple silicon or Intel). Nothing else: the extension carries
its own copy of the `govbot` CLI and runs on Claude Desktop's built-in Node. Windows is
[on the roadmap](https://github.com/chihacknight/govbot/issues/19).

To run a local build (below) you need Node 20+ and the CLI:

```bash
sh -c "$(curl -fsSL https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh)"
```

## Install into Claude Desktop

Step-by-step guide with screenshots: <https://getgovbot.org/dashboard/claude.html>

1. Download [`govbot.mcpb`](https://github.com/chihacknight/govbot/releases/download/nightly/govbot.mcpb)
   and double-click it, or drag it onto Claude Desktop → Settings → Desktop app → Extensions. Click **Install**.
2. Ask *"Use govbot: who are my reps, and how do they align to my values?"*, or pick the
   **who_are_my_reps** prompt.

### For development

Point Claude Desktop at a local build instead, in `claude_desktop_config.json`
(Settings → Developer → Edit Config), then restart it:

```json
{
  "mcpServers": {
    "govbot": {
      "command": "node",
      "args": ["/absolute/path/to/actions/mcp/dist/index.js"]
    }
  }
}
```

### Configuration

| Variable | Meaning | Default |
|---|---|---|
| `GOVBOT_WORKSPACE` | Where the workspace folder lives | `~/govbot-workspace` |
| `GOVBOT_BIN` | Path to your own `govbot` binary (the extension's "Use your own" setting) | the copy in the bundle, else `~/.govbot/bin/govbot`, else `PATH` |
| `GOVBOT_NO_UPDATE_CHECK` | Set to `1` to never check for updates | unset |

## Updating

**The Claude Desktop extension (`govbot.mcpb`).** It includes the CLI, so this is the only update most people need. Claude Desktop only auto-updates
extensions installed from its own directory
([support article](https://support.claude.com/en/articles/10949351)). This one is
distributed privately, so updating is manual: download the latest bundle from

<https://github.com/chihacknight/govbot/releases/download/nightly/govbot.mcpb>

and double-click it, then click **Update**. That URL always points at
the latest build from `main`. Submitting govbot to the extensions directory is the
eventual path to automatic updates.

**A separate `govbot` command-line install.** The extension doesn't use it unless you
set `GOVBOT_BIN`. Re-run the one-line installer; it replaces `~/.govbot/bin/govbot` in place:

```bash
sh -c "$(curl -fsSL https://raw.githubusercontent.com/chihacknight/govbot/main/actions/govbot/scripts/install-nightly.sh)"
```

**How you find out.** At most once a day, in the background, the server fetches
[`govbot-mcp-version.json`](https://github.com/chihacknight/govbot/releases/download/nightly/govbot-mcp-version.json)
from the same release and caches it in `~/.govbot/update-check.json`. If a newer
extension exists, or a CLI you set with `GOVBOT_BIN` is older than the server needs, a short
notice with the steps above appears in `setup_workspace` and `check_local_data`.
The check never delays an answer: offline, it gives up after 3 seconds in the
background and nothing is shown. Ask *"Is my govbot up to date?"* to see the
installed versions and the last check.

**Releasing.** `package.json`'s `version` is the source of truth; bump
`mcpb/manifest.json` with it (`scripts/build-bundle.sh` fails if they differ).
Each nightly bundle ships as `<version>-nightly.<UTC YYYYMMDDHHMM>` (the workflow
passes `GOVBOT_MCP_VERSION` to `build-bundle.sh`), so every night's build is newer
than the last. A local build stays plain `<version>`, which semver ranks above
that version's nightlies, so it never shows an update notice for them.
The CLI shares this version (see `VERSION` and `scripts/versions.py` at the repo root), so the server
tells you when a standalone CLI (a `GOVBOT_BIN` one) is older than the server: same release number or
newer is fine, and pre-release parts (nightly stamps, `+dev`) are ignored. `govbot.cliMin` in
`package.json` is only the floor the release workflow publishes as `cli_min`; the server no longer reads it.

## What it will not do

**It never asks for your address.** Finding out who represents you means a district
lookup, and doing that server-side would mean sending your home address to a
geocoder. Instead Claude asks who your representatives are and points you at
[openstates.org/find_your_legislator](https://openstates.org/find_your_legislator/)
or [congress.gov](https://www.congress.gov/members/find-your-member).

**It never invents a voting record.** Coverage is uneven and the tools say so:
Massachusetts publishes over eleven thousand bills and *zero* roll-call votes, and
Alaska publishes vote totals without recording how individuals voted. Every response
carries a coverage report, so "no results" is never confused with "your
representative did nothing".

**It does not guess between two people with the same surname.** govbot has no
legislator roster — sponsors and voters are names. Every match carries a confidence,
`--min-confidence` gates what can be attributed, and an ambiguous name returns the
candidates rather than a guess. Wyoming has two legislators named Brown; asking about
"Brown" attributes nothing and asks you which one you meant.

## Development

```bash
npm install
npm run build
npm test                # unit tests
./render-snapshots.sh   # regenerate __snapshots__/
```

Drive the server by hand:

```bash
node scripts/mcp-session.mjs __snapshots__/requests-surface.jsonl
```

That script also enforces the rule everything else depends on: **stdout carries
JSON-RPC frames and nothing else.** A stray `console.log` corrupts the transport and
Claude Desktop disconnects without an error message. All diagnostics go to stderr.

## Snapshots

`__snapshots__/surface.json` is the full tool, resource, and prompt surface. The
descriptions in it are shown to people when Claude asks permission to run something,
so changes to that wording are worth reviewing — the snapshot makes them a diff.

## Improvement loop

A Claude Code loop proposes improvements to this experience, builds the ones you
approve, and opens draft PRs with before/after screenshots from the real Claude
Desktop app. Its instructions are in `.claude/skills/mcp-improve/SKILL.md`, and the
scenarios it judges against are in `scenarios/`.

```
 /loop /mcp-improve
   │
   ├─ product-owner agent ── runs scenarios in Claude Desktop ──▶ issue (mcp-loop:proposal)
   │                                                                 │ you add mcp-loop:approved
   ├─ implementer agent ── worktree, tests, snapshots, bundle ──▶ draft PR
   │                                                                 │
   ├─ capture ── main vs PR build in Claude Desktop ──▶ before/after table in the PR
   │                                                                 │ you review / comment
   └─ implementer agent ── addresses comments, re-captures ◀────────┘   you merge
```

**One-time setup on the Mac that runs it:**

1. System Settings → Privacy & Security: give your terminal **Accessibility** and
   **Screen Recording** access.
2. `scripts/desktop-capture.sh setup`. This backs up `claude_desktop_config.json` and
   points its `govbot` entry at `~/.govbot/mcp-under-test`, where each install puts the server *and* a `govbot` CLI built from the same checkout, so PRs that change the Rust query code show it in their screenshots. It also points govbot at
   a separate workspace, `~/govbot-loop-workspace`, so scenarios never edit your own
   `govbot.yml`. Cloned data is shared with `~/govbot-workspace` through a symlink.
3. `scripts/desktop-capture.sh install --ref origin/main`. This builds `main` and
   restarts Claude Desktop on it.
4. In Claude Desktop, set govbot's tools to **Always allow**. Otherwise the
   permission prompt stops every automated run.
5. Clone the data the scenarios use: `cd ~/govbot-workspace && govbot clone il usa wy ma`.
6. `scripts/desktop-capture.sh doctor` should then report everything ok.

**Running it:** in Claude Code at the repo root, run `/loop /mcp-improve`, or
`/mcp-improve` for a single pass. It never takes over the keyboard while you are
using the Mac (5 minutes idle is the default), never merges, and never pushes to
`main`.

**Steering it from GitHub:**

- **Approve a proposal:** add `mcp-loop:approved` to the issue.
- **Reject a proposal:** close the issue as *not planned*.
- **Request changes:** comment on the PR. The loop addresses it on its next pass.

**Web search vs. govbot.** With web search on, Claude Desktop often answers a
legislation question from the web and never calls govbot. In the first real
capture, the rent-bill citation scenario made zero govbot calls. To make
captures exercise the change under review, the loop prefixes prompts with
`MCP_CAPTURE_PROMPT_PREFIX="Use govbot for this. "`. Whether Claude should reach
for local data unprompted is handled by the server instructions and tool
descriptions: they tell Claude to use govbot before web search, and to use the web
only for what govbot cannot answer or for anything after the download date.

The capture camera also works on its own:
`scripts/desktop-capture.sh run scenarios/first-run.yml /tmp/captures`.
