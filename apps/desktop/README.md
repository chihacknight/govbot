# Govbot Desktop

The easy way to connect govbot to Claude. The app is one screen with three sections:

1. **Data** (top): one Download button per state, for its latest data (the current session).
   Earlier sessions (the archive, often several GB) sit behind an **Other versions** link,
   and the app shows the archive's size and asks before downloading it.
2. **Connect Claude**: one click to connect govbot to Claude Code or Claude Desktop, then ask
   Claude about bills, votes and legislators.
3. **Contribute your computer** (coming soon): lend your home connection to scrapers that
   cloud servers can't reach.
 Answers come from data on your computer, with a citation for every claim.
There is nothing else to install: no Node, no Rust, no terminal.

## How it works

The app is a small Tauri window around two programs it ships with:

| Program | From | Job |
|---|---|---|
| `govbot` | `actions/govbot` (Rust CLI) | Lists, downloads, updates and deletes data (`clone --list --json`, `clone`, `delete`) |
| `govbot-mcp` | `actions/mcp`, compiled by Bun into one file | The MCP server Claude runs; needs no Node |

On every launch the app copies both into `~/.govbot/bin/` (`govbot.exe` and
`govbot-mcp.exe` on Windows; a copy Claude has open there is replaced on the next launch) (where `install-nightly.sh` puts
the CLI and where the MCP server already looks for it) and makes `~/govbot-workspace`, the
MCP server's default workspace. Then:

- **Claude Code:** `claude mcp add govbot --scope user -e GOVBOT_WORKSPACE=… -e GOVBOT_BIN=… -- ~/.govbot/bin/govbot-mcp`.
  Status is `claude mcp get govbot`; Disconnect is `claude mcp remove --scope user govbot`.
- **Claude Desktop:** adds `mcpServers.govbot` to its `claude_desktop_config.json`
  (Mac: `~/Library/Application Support/Claude/`, Windows: `%APPDATA%\Claude\`, Linux, where
  only community builds exist: `~/.config/Claude/`), after saving a dated
  `claude_desktop_config.govbot-backup-*.json` next to it. Other servers and settings are kept;
  a config that isn't valid JSON is never overwritten. Restart Claude Desktop afterwards.
- **Data:** jurisdictions and their repos come from the repo's `catalog.json` (`history` repos are
  the archive; `session` and `live` repos are the current session). What's downloaded, and its
  size, comes from `govbot clone --list --json --govbot-dir ~/govbot-workspace/govbot_data`.
  Downloads run `govbot clone <code>:current` or `<code>:archive`; Delete runs the same with
  `govbot delete`.

Outside programs are always run with an argument list, never a shell string. The app finds
`claude` through the login shell's `PATH` on Mac and Linux, because apps opened from the Dock
or a menu don't get it; on Windows it also looks for `claude.exe`/`claude.cmd` in
`%USERPROFILE%\.local\bin` and `%APPDATA%\npm`. Windows runs them without flashing a console.

## Connect states

Each Claude client is always in exactly one state (`ClientState` in
`src-tauri/src/connect.rs`; the window's `view()` in `src/routes/+page.svelte` has a case for
every one, and `npm run check` fails if a new state isn't handled). Every state change, warning,
error and connect/disconnect is appended to `~/.govbot/logs/desktop.log` as one JSON line, so a
situation the app doesn't handle yet is still on record.

| State | How it's detected | Card shows | Actions |
|---|---|---|---|
| `not_installed` | Code: no `claude` on the login PATH. Desktop: no `Claude.app` (Mac), no `%LOCALAPPDATA%\AnthropicClaude` or settings folder (Windows), no settings folder (Linux) | Not installed | Get Claude ↗ |
| `not_connected` | No `govbot` server in Claude Code's user config (`~/.claude.json`) / Claude Desktop's `mcpServers` | Not connected | Connect |
| `connected` | Our entry (command = `~/.govbot/bin/govbot-mcp`), program present; Code: `claude mcp get` says `✔ Connected` | Connected | Disconnect |
| `connected_via_extension` | Desktop only: the govbot `.mcpb` extension is installed and turned on | Connected (manage it in Claude's settings) | none |
| `needs_restart` | Desktop only: we wrote the entry after the running Claude Desktop started | Restart Claude | Disconnect |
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
npm run tauri dev                 # live-reloading window
npm run check                     # svelte-check
(cd src-tauri && cargo test)      # backend tests, in a throwaway HOME
npm run tauri build               # Govbot.app + .dmg in src-tauri/target/release/bundle/
```

To try it without touching your real Claude settings, start it with another home folder:
`HOME=/tmp/govbot-try src-tauri/target/release/bundle/macos/Govbot.app/Contents/MacOS/govbot-desktop`.

The mascot is a plain crop of the middle robot in `assets/govbot-mascot.jpeg`:
`assets/govbot.png` (on its paper, the app icon: `npx tauri icon assets/govbot.png` makes
`src-tauri/icons/`) and `assets/govbot-clear.png` (paper made transparent by
`scripts/mascot-transparent.py`, used in the window so it sits on the page colour).

The UI reuses the site's design system (`docs/src/dashboard/assets/govbot.css`) and flags;
it opens in the light theme, and the header's Theme menu switches to the dark theme or Match
system (saved in `localStorage["govbot-theme"]`). The look is one flat page colour, panes that
lift off it with a soft shadow, and frosted glass for anything floating over content (the
header menu, and the header itself once you scroll). Those surfaces are the `--app-*` tokens at
the top of the page's styles, so a future theme only overrides tokens.

## Release

`.github/workflows/desktop-release.yml` builds every PR that touches the app (and on
`workflow_dispatch`) for Mac Apple Silicon and Intel (`.dmg`), Windows (`-setup.exe`) and
Linux (`.AppImage`, `.deb`). A `desktop-v*` tag publishes them as the repo's latest release
under fixed names (`Govbot-mac-arm64.dmg`, `Govbot-mac-x64.dmg`,
`Govbot-windows-x64-setup.exe`, `Govbot-linux-x64.AppImage`, `Govbot-linux-x64.deb`), which
the website's download page (`docs/src/dashboard/desktop.html`) links through
`releases/latest/download/<name>`. Mac builds are signed and notarized when the Apple secrets
listed in the workflow are set; Windows builds are unsigned for now.

Next: Windows signing, auto-update, and the volunteer "Helper" screen (see the plan in the
PR description).
