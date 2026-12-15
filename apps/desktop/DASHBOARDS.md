# Dashboards: the contract

Govbot Desktop is a set of dashboards over local data catalogs. **For You** and **Explore** are the
two defaults. The **+** tab adds more dashboards from the registry or lets you create your own with
Claude. This file is the contract every part builds against: the manifest, the catalog registry
fields and the bridge messages. Change it only in the same commit as the code that follows it.

## 1. A dashboard is a folder

`<workspace>/dashboards/<id>/` holds `dashboard.json` plus `index.html` and its assets.
Schema: `schemas/govbot.dashboard.schema.json`.

```json
{
  "id": "housing-votes",
  "name": "Housing votes",
  "version": "0.1.0",
  "author": "Jane Doe",
  "description": "How my state rep voted on housing bills.",
  "icon": "home",
  "entry": "index.html",
  "bridge": 1,
  "catalogs": [
    { "id": "legislation-il", "required": true },
    { "id": "fec-donors", "required": false }
  ],
  "listens": ["location", "issues"]
}
```

- `id`: `^[a-z0-9][a-z0-9-]{0,62}$`, equal to the folder name. `for-you` and `explore` are reserved.
- `catalogs[].id` must be an `identifier` in the registry (section 2). A required catalog that is not
  installed means the tab shows "Needs: ..." with an Install button instead of the dashboard.
- `listens` is optional. Without `"location"` or `"issues"` the host never sends that setting.
- `entry` is a path inside the folder. No `..`, no absolute paths, no backslashes.
- `govbot.js` and `govbot.css` sit at the folder root, copied unchanged from
  `apps/desktop/dashboards/sdk/`; the entry page loads both. `apps/desktop/dashboards/starter/` is a
  working folder to copy.

## 1a. The shell: tabs, gear, listing

The header reads: **For You | Explore | one tab per installed dashboard | +**, and a **gear**
(`aria-label` "Settings") on the right that opens Settings. Tabs show the manifest `name`.

- **Listing.** The host command `dashboards_list` reads `<workspace>/dashboards/*/dashboard.json`
  and returns `{ dashboards: [{ id, name, version, description, icon }], problems: [{ folder, message }] }`.
  A folder is a tab only if `id` equals the folder name exactly (no trimming) and matches the id
  rule, is not reserved, and `name` is present, at most 40 characters and not a built-in tab name
  (For You, Explore, Settings, Add, +). "Not a built-in tab name" means it does not look like one. A name is folded, then compared with For
  You, Explore, Settings, Add and `+`: look-alike letters (Cyrillic and Greek twins, accented, full-width and
  styled letters) count as the Latin letter, `i`, `I`, `l`, `1` and `|` are one letter (and `0` is `o`), and
  spaces (no-break, ideographic, Hangul fillers), punctuation, combining marks and invisible characters are
  dropped. The fold is one table, `dashboards/name-fold.json`, made by `scripts/gen_name_fold.py`; the host,
  Build with Claude Code, the MCP server's `create_dashboard` and the registry builder all read it (never a
  language's own idea of a letter), and all are held to `dashboards/name-rule-cases.json`. It is not
  exhaustive, and the tab bar marking dashboard tabs is the real answer. The schema (so `dash check`)
  holds only the plain-spelling version of it. Anything
  else goes to `problems`, which the **+** tab shows as
  "Dashboards that can't be used". Folders are untrusted: linked folders and a `dashboard.json`
  that is not a plain file of at most 64 KiB are refused, control and invisible formatting
  characters are removed from text (one cleaner, `dash_frame::clean`, for the listing and the
  host), and the read runs off the main thread. The listing only reads those text fields; `entry`,
  `bridge` and `catalogs` are checked by `govbot dash check` (the Draft label, section 5) and by
  the host (section 3). `icon` is passed along but not drawn yet.
- **Tab menu.** Each installed tab has a small menu: Reload (re-reads the list), Open folder
  (`dashboard_folder`, id-checked), Check sources (the section 3 toggle) and Remove. Arrow keys,
  Home, End and Escape work. Remove deletes the dashboard's folder (after asking), never follows a link,
  and refuses a dashboards folder that is itself a link.
- **+ tab.** "Create your own" (section 5) and "Browse" (the ready-made dashboards of section 1c).

## 1b. The built-in dashboards: For You and Explore

For You and Explore are Svelte tabs, not folders, but each has a manifest like any dashboard:
`apps/desktop/dashboards/builtin/for-you.json` and `explore.json`, compiled into the app
(`catalogs::built_in`). `scripts/test_builtin_manifests.py` holds them to the folder manifest's rules (their id, name, `entry: "built-in"` and the `legislation-*` family are the differences). They read the same catalogs through the same layer:

- **What they read.** For You: the person's state's legislation and Congress's (both required),
  and Chicago's council, executive orders and campaign money (optional); it listens to location
  and issues. Explore: every state's legislation, one of which is required; it listens to nothing.
- **Families.** Only a built-in may name `legislation-*` (every `legislation-` catalog in the
  registry). `"of": "location"` makes the family's required one the person's own state. `dash
  check` refuses both in a folder, and the app ignores them there.
- **Earlier sessions.** A `legislation-` catalog names the current session's repos, but bills
  and votes are read from every cloned repo of the place, so with only earlier sessions
  downloaded it counts as installed, as those (`coverage.part` is `archive`). One state on
  disk that Explore may not read is one failure on the map, not a blank map.
- **The gate.** Every command those tabs call for data (`my_audit`, `my_chamber_audit`,
  `my_tag`, `locate_ward`, `people_roster`, `fetch_roster`, `query_bill`, `explorer_catalog`,
  `explorer_overview`, `exec_orders`, `donors`, `donors_all`) first passes `catalogs::reads`:
  the tab's manifest names the catalog (`catalogs::catalog_of` maps a place code to it), and the
  person hasn't removed it in Settings. A command both tabs call names both.
- **Needs.** `dashboard_needs(dashboard, state?)` returns `[{ id, title, install }]`, the required
  catalogs not on this computer (`install` is the id Install adds, or null when the person must
  choose a state). `src/dashboards/Needs.svelte` shows "Needs: ..." with Install: in place of
  Explore, and above For You once the person has said where they live (before that, For You's
  own setup asks, and gets the data). A folder dashboard gets the same, in place of the
  dashboard, before its page loads. `scripts/test_builtin_manifests.py` checks the two manifests.
- **Request a catalog.** In "Needs" and in Settings' Saved data catalogs: a GitHub issue
  (`.github/ISSUE_TEMPLATE/catalog-request.md`), opened in the person's browser, filled in with the
  questions and the app's version and tab. Nothing about the person goes in it.
- **Used by.** `catalogs_list` lists the built-ins in each catalog's `used_by`, with `required`
  when the manifest names that catalog as required, so Remove can say what each tab will do.
  A family never marks one state required.

## 1c. Ready-made dashboards: `dashboards/registry.json`

The repo's `dashboards/<id>/` folders are dashboards anyone can add from the **+** tab's Browse list.
`dashboards/registry.json` lists them and is generated, never edited by hand:
`python3 scripts/build_dash_registry.py` writes it, `--check` (a step of `deploy-docs.yml`, which also
runs on a PR touching `dashboards/**`) fails when it is out of date or a folder breaks a rule below.
Schema: `schemas/govbot.dashboards.registry.schema.json`.

```json
{ "schema": 1, "dashboards": [ {
  "id": "my-legislators-votes", "name": "My legislators' votes", "version": "0.1.0", "author": "Govbot",
  "description": "...", "icon": "vote",
  "catalogs": [ { "id": "legislation-il", "required": true } ], "listens": ["location", "issues"],
  "size_bytes": 23359,
  "files": [ { "path": "index.html", "size": 18000, "sha256": "..." } ]
} ] }
```

- An entry carries the manifest's `id`, `name`, `version`, `author`, `description`, `catalogs` and
  `listens`, and **every file** of the folder with its size and SHA-256. A folder is a ready-made
  dashboard only if: its name is the manifest `id`; every catalog it names is in `catalogs/data.json`;
  `govbot.js` and `govbot.css` are byte for byte the SDK's; it holds at most 200 files, 2 MiB a file and
  10 MiB in all, plain files only, no dot-names, and only `html css js json svg png jpg jpeg webp gif txt md`
  files. Every file name also passes the rule Govbot's own writes follow (`dashboards.rs` `path_problem`):
  no instruction files a coding agent obeys (`CLAUDE.md`, `AGENTS.md`, `GEMINI.md`, ...), no files a build tool
  runs code from (`package.json`, `*.config.js`, ...), no Windows device names. The builder, the app's list
  reader and Add each refuse such a name, so a registry dashboard can never put one in the person's folder. `actions/govbot/tests/dash_check.rs` runs `govbot dash check` on each folder with the real
  catalog registry, so a ready-made dashboard passes the same check as one Claude makes.
- **Where it is read from.** `registry.json` is **built into the app** (like `catalogs/data.json`), so the
  list and every hash are part of the release the person installed, not something read from the
  network. Add downloads `<id>/<path>` from
  `https://raw.githubusercontent.com/chihacknight/govbot/<commit>/dashboards/`, where `<commit>` is the
  commit the app was built from (`build.rs` reads `GITHUB_SHA`, or `git rev-parse HEAD`; the release
  job builds a commit of `main`). A push to `main` after that cannot change what an installed app
  adds: the files must match the built-in hashes, and the list can only change in a new release. A
  release build that does not know its commit adds nothing and says to update. `GOVBOT_DASHBOARDS_URL`
  (a local server, for tests) is honoured only by a debug build. The address is never read from the
  registry. **A dashboard in `dashboards/` therefore reaches people only with the next release.**
  A local build from an unpushed commit cannot download (the commit is not on GitHub): set
  `GOVBOT_DASHBOARDS_URL`.
- **Pass 2 (proposed, not built): sign the list.** The hashes are as trustworthy as the release they ship
  in. To let the list move without a release, sign `registry.json` with a key whose public half is
  built into the app (a detached signature next to it, checked before anything is read; the updater's
  key and TUF-style signed heads are the models, see the P2P distribution record), and refuse a list
  that is older than the one the app last saw. Until then, no unsigned list is trusted.
- **Browse** (`dash_browse`) lists the entries with what is in the dashboards folder: for the folder
  of the same name, its version and **who made it**, and for each catalog the dashboard names whether
  it is on this computer. The card also says what the dashboard can see of the person (`listens`) and what Add
  will bring ("downloads X" or, for a live catalog such as campaign money, "turns on X"), with "(about N MB)" for a git catalog: the window asks GitHub's repository size (`src/repoSize.ts`, the same call the first-run download uses): once per repository, kept for a day in local storage, a refusal or no network remembered for 15 minutes with no retry, and then the card says it can be a large download). An entry
  that breaks a rule (a bad file name, a file over the limits, a missing hash, a repeated id) is left
  out and logged; one mistake does not hide the rest. A registry with another `schema` number says to
  update Govbot Desktop.
- **Add never replaces a folder it did not make.** Add writes `<workspace>/dashboards/.installed/<id>.json`
  (version and every file's hash). A folder is Govbot's to replace only if that record exists and the
  files in the folder still match it exactly (a dot-name such as `.DS_Store` does not count).
  Otherwise the card has no button and says why: the folder is **yours** (no record: a dashboard Claude
  made, or one you copied in, or a link, or a name that differs only in capitals, which a Mac or
  Windows disk treats as the same folder) or **changed** (you edited a dashboard after Govbot added it). Move
  or rename your folder, then add the original. The check runs again after the download, just before
  the swap.
- **Add** (`dash_add`, a job `dashboard:<id>`; the button says **Update** when Govbot's own untouched
  copy is older and **Open** when it is current). The window sends only an id; the entry comes from the
  built-in list. It downloads each file under the limits, holds it to its size and SHA-256, writes it
  to `<workspace>/dashboards/.adding-<id>/`, checks that `dashboard.json` is a manifest the tab bar
  accepts and matches the entry (name, version, catalogs, entry page), writes the record, and swaps the
  folder in (the old copy and the old record are put back if the swap fails). Then it downloads each
  **required** catalog that is not installed, each as its own job in the jobs list. If one fails the
  dashboard stays, its tab shows "Needs: ..." and the error names the catalog. Only then does the
  window open the tab. Steps: Downloading, Checking, Getting its catalogs.
- Nothing runs during Add. The dashboard host runs the page later, in the sandbox of section 3.

## 2. The catalog registry: `catalogs/data.json`

A Project Open Data v1.1 (DCAT-US) catalog, the format data.gov uses and the one our data repos
already publish (`schemas/*.data.json`). Every dataset uses the standard fields (`identifier`,
`title`, `description`, `keyword`, `publisher`, `contactPoint`, `license`, `accessLevel`,
`modified`, `accrualPeriodicity`, `landingPage`, `references`, `distribution[]`) and one extension:

```json
"x-govbot": {
  "kind": "git",
  "types": ["bills", "votes", "people"],
  "repos": ["govbot-data/il-104th"],
  "coverage": "current-session",
  "x-filesystem-path": "country:us/state:il/sessions/{session}/bills/{bill_id}/metadata.json",
  "size_bytes": 812000000
}
```

```json
"x-govbot": {
  "kind": "live",
  "types": ["committees", "totals"],
  "needs_key": "fec",
  "ttl_hours": 24
}
```

- `identifier`: `^[a-z0-9][a-z0-9-]{0,62}$`. It is the catalog id dashboards name.
  Legislation is `legislation-<jurisdiction code>` (`legislation-il`, `legislation-usa`).
  First others: `chi-council`, `federal-executive-orders`, `fec-donors`, `il-elections`.
- `kind: git`: the app clones `repos` like legislation today, and the catalog is installed only
  when every one of them is cloned. `coverage` says which repos it names: `current-session` (the
  current session's; earlier sessions are other repos, listed under `distribution`) or
  `earlier-sessions` (a place with no current-session repo yet lists its earlier-session repos).
  `earlier_repos` (with `current-session`, when there are any) names the earlier sessions' repos;
  with all of them cloned the catalog counts as installed, as those (section 3).
  Bills and votes are read from every cloned repo of the place, so once earlier sessions are
  downloaded too, a query returns them as well, and the copy's `holds` says so ("104th and
  earlier sessions"; section 3). `kind: zip`: one archive at
  `distribution[].downloadURL` that the host downloads, unpacks (refusing any name that leaves the
  folder), checks and only then swaps in (`chi-council`: the City Council's nightly `chi-data.zip`).
  The host caps the download, the unpacked size and the count of files and folders, refuses a
  name more than 16 parts deep or with a part over 255 bytes, and checks the totals before
  writing anything (`chi_data.rs` `LIMITS`); the council's address is built into the app, not
  read from the registry.
  `kind: live`: only the Rust host fetches it, from `distribution[].accessURL` (or `downloadURL`),
  and saves the result with its fetch time and the URL it came from. Dashboards only ever read the
  saved copy. Removing a live catalog in Settings turns it off until it is added again: Home
  stops fetching executive orders or campaign money too (`catalogs::reads`).
- `types`: the record types `query` accepts for this catalog (section 3). Today: legislation and
  `chi-council` have `bills`, `votes` and `people`; `federal-executive-orders` has `orders`;
  `fec-donors` has `totals` (one row per member of Congress saved), `pacs` (the committees that
  gave, top five per member) and `employers` (the FEC's sums by employer, top five per member);
  `il-elections` has `races` and `candidates`.
- `needs_key`: the name of a key the person saves in Settings (today only `fec`). Keys never reach
  a dashboard and never appear in a saved file or an error.
- The file is generated by `scripts/build_catalog.py` (legislation from `catalog.json`, the rest from
  its `other_datasets()`); never edit it by hand. CI (`scripts/check_catalogs.py`) validates it against
  the vendored Project Open Data v1.1 schema (`schemas/pod-v1.1/`; `bureauCode` and `programCode`
  are not required, as POD asks them of federal agencies only) and checks `x-govbot`.

## 3. The bridge

A dashboard runs in `<iframe sandbox="allow-scripts">` served from `govbot-dash://<id>/` (on
Windows, where WebView2 serves custom schemes as `*.localhost`: `http://govbot-dash.localhost/<id>/`).
`src-tauri/src/dash_frame.rs` serves the files, only from the dashboard's folder (no `..`, hidden
names, backslashes, `:` or symlinks out), and builds the frame's URL (`dashboard_frame_url`).

- **One page.** A dashboard is one HTML page (`entry`, default `index.html`) and its assets. The
  page loads only by the URL the host asks Rust for, which carries a one-time `?load=` token (good
  for one request, for that page, for 60 seconds). Any later page load in the frame, including a
  link to `details.html` in the same folder, `?tab=2` or `location.reload()`, is treated as the
  dashboard trying to leave: the host removes the frame and offers Reload. Use tabs or sections
  inside the one page instead.
- **The page's CSP** names only that dashboard (`<me>` below), so one dashboard can't load
  another's files:
  `default-src <me>; script-src <me> 'unsafe-inline'; style-src <me> 'unsafe-inline'; img-src <me> data:; connect-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; object-src 'none'; form-action 'none'; base-uri 'none'; webrtc 'block'`.
  Every other response (scripts, styles, pictures, refusals) gets
  `default-src 'none'; style-src 'unsafe-inline'; img-src data:`, so an `.svg` opened on its own
  runs nothing. Every response also has `X-DNS-Prefetch-Control: off`, `nosniff`, `no-store` and
  `Access-Control-Allow-Origin: *` (the frame's origin is opaque, and `<script type="module">` is
  fetched in CORS mode: without it a module never runs).
- **The window's CSP** has `frame-src govbot-dash:` (`tauri.conf.json`), and on Windows
  `frame-src http://govbot-dash.localhost` (`tauri.windows.conf.json`), so a frame can't navigate
  to any other site. The window's navigation hook (`dash_frame::allow_navigation`) allows only the
  app, `about:blank` and dashboard pages, and the `.localhost` names only on Windows.
- **No Tauri IPC.** Tauri counts `govbot-dash` as one of the app's own origins on every platform,
  and app commands from its own origins skip the ACL, so capabilities guard nothing here. What
  keeps a dashboard frame from the app's commands is engine and wry behaviour:
  - Mac and Linux: Tauri's scripts and its invoke key go to the main frame only, and Tauri drops a
    message without the key.
  - Windows: WebView2 injects `invoke` and the key into every frame, but wry listens only to the
    top-level WebView2 message event, never a frame's, so a frame's message never reaches Tauri.
  - Everywhere: the IPC `fetch` is blocked by the page's `connect-src 'none'` (and Tauri can't
    parse the frame's `Origin: null`).

  Because an update could change any of that, `src-tauri/tests/dash_ipc.rs` checks it on every
  Desktop build on each platform: the app's real config, a real webview, and a dashboard frame
  calling a command by every IPC route, the real key replayed included (a `srcdoc` child it
  makes, which would try them too, must be stopped first); no call may reach Rust (`GOVBOT_DASH_IPC_TEST=1 cargo test --test dash_ipc`; it opens
  a window). A unit test pins tauri, tauri-runtime-wry and wry in `Cargo.lock` so a bump stops
  until that probe has run again. Also never give a capability `remote` URLs matching
  `govbot-dash` or any `localhost` host (a test checks): harmless today, a door later.
- **No WebRTC, and no way out past the CSP that we know of on Linux and Windows.** `connect-src` doesn't
  cover WebRTC, WebTransport, `<link rel=preconnect>` or `<link rel=dns-prefetch>`, and no
  shipping engine enforces `webrtc 'block'`:
  - a dashboard that names `RTCPeerConnection`, `RTCDataChannel` or `WebTransport` in any file
    (escaped forms and UTF-16 included) does not run at all: Rust refuses its page, the host says
    why. So does one past 2000 files or 20 MB, which is more than Govbot will read to check;
  - a Tauri init script runs first in every frame (`dash_frame::FRAME_SCRIPT`): it sets those
    constructors and `webkitRTCPeerConnection` to `undefined`, non-configurable, and stops any
    `srcdoc` frame before it parses (a dashboard has no use for one, and it is the one child CSP
    can't refuse). Every served page carries `X-DNS-Prefetch-Control: off`;
  - on Linux WebKitGTK's own WebRTC setting is off, and the webview's network goes through a dead
    proxy (`dash_frame::DEAD_PROXY`) for every host but `api.github.com` (`localhost` too, only
    under `tauri dev`: `dash_frame::net_direct`), so a preconnect goes nowhere, `localhost`
    included, and the engine looks no name up for it;
  - on Windows the main window's WebView2 switches (`tauri.windows.conf.json`, tested to be
    `dash_frame::webview2_args(DEAD_PROXY, false)`) send its network through the same dead proxy,
    for every host but `api.github.com` (the app's own pages and `govbot-dash.localhost` are
    answered inside the webview, before any proxy), with `<-loopback>` so a preconnect to
    127.0.0.1 or `localhost` goes there too. `tauri dev` on Windows takes
    `--config src-tauri/tauri.windows-dev.conf.json`, which lets `localhost` (its dev server)
    through. Windows CI requires a dashboard's preconnect to a real host name to reach the
    proxy (`dash_ipc`), and wraps it in a DNS packet capture that fails if any of the
    dashboard's names is looked up. That runs on every build against the runner's Evergreen
    WebView2, which is not pinned, with both a listening stand-in proxy and the app's dead one
    (`tests/dash_ipc_dns.ps1`, also in the release build). Windows counts as cleared only when its
    WebView2 is a stable runtime at least the one that check passed on
    (`dash_frame::WEBVIEW2_PROVEN`) and nothing outside the app replaces those switches, the
    runtime or its channel: a `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`,
    `WEBVIEW2_BROWSER_EXECUTABLE_FOLDER`, `WEBVIEW2_RELEASE_CHANNEL_PREFERENCE`,
    `WEBVIEW2_CHANNEL_SEARCH_KIND` or `WEBVIEW2_RELEASE_CHANNELS` variable (set at all, even
    empty), or an `AdditionalBrowserArguments`, `BrowserExecutableFolder`,
    `ReleaseChannelPreference`, `ChannelSearchKind` or `ReleaseChannels` WebView2 policy, per
    machine or per user (`dash_frame::webview2_overridden`). On a Windows dev machine with an older
    WebView2 or any of those variables set, `cargo test`'s
    `something_outside_the_app_that_replaces_webview2s_switches_is_found` fails for the same reason
    (it prints the version and what it found): update WebView2 or unset the variable.

  - on macOS 14 and up WKWebView's data store gets the same dead proxy before any window exists
    (`dash_frame::engine_guard`), with failover to direct connections off, and WebKit's DNS
    prefetching off (its preference and its `LinkDNSPrefetchEnabled` feature, both private API:
    Govbot Desktop is downloaded directly, not from the App Store). Proven on macOS CI
    (`dash-frame-mac`, which now fails the build if it stops passing; `MAC_PROVEN` in
    `dash_frame.rs`). One gap: WKWebView sends loopback (127.0.0.1, localhost) around its proxy,
    so a dashboard's preconnect can still open a connection to a port on the person's own
    machine; that tells nothing to the outside. macOS 13 and older have no WKWebView proxy, and
    a WebKit without those DNS switches is not trusted either: both stay uncleared.

  On an engine not cleared (`dash_frame::engine_cleared`: macOS 13 and older, a WebKit without
  the DNS switches, a Windows whose WebView2 switches are overridden), a dashboard's preconnect
  may open a connection and have its host name looked up. What a dashboard could send that way:
  - the person's districts and preset issues, from `settings`;
  - their members of Congress, from `fec-donors` rows (each FEC id spells out state and district);
  - which issues they have, by `tag` filters on votes and the topics on bill rows (only issues
    `settings` gave are accepted or shown; custom topics never);
  - which places they follow, from the catalogs `hello` says are installed (the states, and Chicago if
    `chi-council` is installed);
  - their IP address and when they use the app, from the connection itself.

  So on an engine not cleared the host withholds the first three from dashboards that aren't
  Govbot's own (`settings_withheld`: no `settings`, `fec-donors` answers `not-installed`, no `tag`
  filter, no topics on bill rows), and says so above the dashboard. This is on (`WITHHOLD_SETTINGS_FROM_UNTRUSTED`) until
  Q55 is decided; on Linux and Windows it changes nothing. The last two stay.
  `src-tauri/tests/dash_ipc.rs` checks the engine side in a real window.

A dashboard has no same-origin access and no Tauri IPC. It talks to the host only with
`postMessage`, through `govbot.js` (ship it in every dashboard; never hand-roll the messages).

What `govbot dash check` relies on the host for. The check reads text, and a clean result means
"nothing found", never "proven": plain code that builds a forbidden thing in pieces passes it, so
the host's duties above are the fence and the check is the early, plain-worded warning:

- **Same text.** The host serves HTML, JS, CSS, text and Markdown as UTF-8 (`charset=utf-8`) with
  `nosniff`, so the browser reads the text the check read. The check rejects a charset other than
  UTF-8 and NUL or ESC bytes (`bad-encoding`), and reads UTF-16 files that have a byte-order mark
  as a browser would.
- **Same files.** The host serves no name that starts with a dot, so the check skips them too
  (`.DS_Store`, `.git`, `.claude`) and reports a page that names one (`missing-file`). `Thumbs.db`
  and `desktop.ini` are read only if a page names them.
- **WebRTC and popups.** A folder with any file that names `RTCPeerConnection`, `RTCDataChannel` or
  `WebTransport` is `uses-webrtc`, and the host does not run it. The host reads every file, whatever
  its name or type (notes, hidden names and pictures too), as a substring (`RTCPeerConnectionIceEvent`
  counts), as written and with `\u`, `\x` and `&#..;` escapes decoded, and the check does the same
  (and decodes octal escapes too); a name built at run time is made
  harmless by the host's first script, not by the check. The sandbox has no `allow-popups`, so
  `window.open` finds nothing; the check still flags the literal.
- **Prefetch and preconnect.** `X-DNS-Prefetch-Control: off` stops `dns-prefetch` only, and on the
  Mac nothing stops `<link rel=preconnect>` (see the WebRTC bullet). The check refuses the
  literal words `prefetch`, `preconnect` and `prerender` and addresses built in pieces
  (`"https://" + host`); a link built from other pieces is not caught.
- **No navigation.** The host refuses every navigation of the frame away from its page (the end of
  this section).

Every message is an object with `govbot: 1`. Requests carry an `id` (a string the dashboard
picks); the host answers each with the same `id`:

```
request  { govbot: 1, id, type, ...fields }
response { govbot: 1, id, ok: true, result }  |  { govbot: 1, id, ok: false, error: { code, message } }
event    { govbot: 1, event, data }           (host to dashboard, no id)
```

Requests:

| type | fields | result |
|---|---|---|
| `hello` | `bridge: 1` | `{ dashboard: id, catalogs: [{ id, installed, updated, fetched_at, coverage }], theme: "light"\|"dark", listens }` |
| `query` | `catalog`, `request: { type, filter?, sort?, limit?, offset? }` | `{ rows, total, catalog: { id, modified, fetched_at, coverage }, person? }` |
| `settings` | none | `{ location?: { state, districts: [{ ocd, kind, name }] }, issues?: [{ slug, label }] }` |
| `show` | `ref`, `rows: [_id]`, `label` | `{}` |
| `open-sources` | `ref` | `{}` (the host opens its Sources drawer) |
| `resize` | `height` | `{}` |

- `query`: `catalog` must be in the manifest and installed, and `request.type` must be in that
  catalog's `types`; otherwise the error code is `not-declared`, `not-installed` or `bad-type`.
  A filter, sort or limit that can't be used is `bad-request`; saved data that can't be read is
  `failed`, with a fixed message (the details, which can hold paths or the person's issues, stay
  in the app's log). `filter` is an object of field to value (equality) or `{ "contains": text }`
  (ignoring case); on a list field (`sponsors`) it passes when any element does, and a missing
  field equals only `null`. `sort` is a field name, with a leading `-` for descending (`"-signed"`);
  empty values sort last. `limit` defaults to 100 and is capped at 1000; `total` is how many rows
  matched before `offset` and `limit`. Legislation `votes` come from `govbot query votes`, which
  filters them itself: only `session`, `bill`, `person`, `chamber`, `motion` and `tag` can be
  filtered, and they come in govbot's order (no `sort`). `person` is a name or, better, a `people`
  row's `ocd_person` id: govbot then tries every name the roster lists for them ("Simmons, Mike" for
  Mike Simmons-Gessesse). With a `person` filter the answer has `person: { query, matched }`;
  `matched: false` means govbot found no one by that name in the records, which a page must say
  rather than show as no votes. `tag` is an issue slug, and only one of
  the issues `settings` gives this dashboard (so only when its manifest `listens` to `issues`):
  any other is `bad-request`, otherwise guessing tags would reveal the person's own topics. Bill
  rows' `tags` and `tags_below_threshold` hold only those issues too (none when the dashboard
  doesn't listen to `issues` or its settings are withheld): the person's other topics, custom ones
  included, are taken out before any filter runs. Numbers sort before text; `fec-donors` rows carry their own `fetched_at`,
  and the catalog's is its oldest member's. Every row carries `_id`
  (`<catalog>/<type>/<key>`, stable across sessions) and `_source` (a `Citation`:
  `{ repo, commit, path, source_url }`, as in `politicians/audit.ts`). A row that isn't from a git
  repo has the catalog id as `repo` and its saved file, relative to the Govbot folder, as `path`.
  Rust: `catalogs::query` (`src-tauri/src/catalogs.rs`), command `catalog_query`. The host's bridge
  (`src/dashboards/bridge.ts`) checks the shape first (at most 20 filter fields) and always passes
  its dashboard's id, so the catalog layer checks the manifest too.
- Dates and coverage. `hello`'s `updated` is when the copy on this computer last changed (ISO).
  A query's `modified` is the data's own date (for bills, their newest action; for votes, the newest
  roll call read, whatever the filters), `null` when the
  data has none (executive orders);
  `fetched_at` is when a live copy was fetched. `coverage` is `{ part, holds, stale }` from the
  catalog layer: `part` is legislation's `current` or `archive` (the group of repos the catalog layer
  read, not a promise about terms), `holds` says what the copy holds in words, `stale` is a live copy past its refresh time. Show `holds` next to the
  date, as the Sources drawer does; don't infer "this term only" from `part` (a live repo can hold
  every session, and bill queries read every repo of the place).
- `settings`: only the keys the manifest `listens` to. Location is districts only. Issues are
  Govbot's own issue chips only: an issue the person defined is named by their own words, so it
  is never sent. **The address is never sent, stored or logged.**
- `show`: marks a data point on screen. `ref` is a dashboard-chosen string, `rows` are the `_id`s
  the point was computed from, `label` says what it is ("Votes on housing: 41"). The host builds
  the Sources section from its own copy of those rows, so a dashboard cannot invent a source or
  an "Official record" label.
- Other codes a call can fail with: `not-now` (`open-sources` answers it unless it follows a click
  in the dashboard, which is what `govbot.js`'s Source button is), `busy` (too many queries at
  once: try again), `too-many-rows` (the page has read too many distinct records: reload it),
  `unknown-ref` and `unknown-row` (a `ref` or row the host never saw), `failed`. The host's own
  section on the bridge lists every limit.

- `show` limits: `ref` 1 to 200 characters, `label` 1 to 300, `rows` a list of at most 5000
  `_id` strings, at most 5000 refs per page load (`too-many-shows`). It refuses an `_id` the host never handed this
  page (`unknown-row`).
- `open-sources` refuses a `ref` that was never shown (`unknown-ref`), and opens the drawer only
  right after a click in the dashboard, never over an open drawer, and less often each time the
  person closes one the dashboard opened and it comes back within 10 s (`not-now`). `govbot.js`'s Source button is a click.
- `resize`: at most 10000 pixels, applied once per animation frame.
- Other error codes: `bad-request` (wrong shape), `bad-bridge`, `busy` (more than 8 queries at
  once: try again), `too-many-rows` (the page has read 200000 distinct records: reload it),
  `too-many-shows` (5000 points shown: reload it),
  `failed` (the catalog layer failed; its own message never reaches the dashboard). A message that
  isn't `{ govbot: 1, id, ... }` from the dashboard's own frame gets no answer at all. An answer
  to a page that has since been reloaded or replaced is dropped.

Events: `settings` (when location or issues change, same shape as the `settings` result, only to
dashboards that listen), `theme` (`"light"`/`"dark"`), `check` (`{ on: boolean }`, when the tab's
"Check sources" toggle changes; `govbot.css` outlines every point that went through `govbot.show`).

`govbot.js` (version 1) gives a dashboard `query(catalog, request)`, `settings()`, `show(el, value,
rows, label?)`, `openSources(ref)`, `resize(height?)`, `hello()`, `on(event, fn)` and `info` (the
`hello` result). Each call returns a promise that rejects with an `Error` whose `code` is the
host's error code, or `timeout` (no answer in 30 s: a busy computer can be slow the first time a
dashboard opens), `no-host` (not inside Govbot) or `bad-request`. While a `hello` or `query` has gone
unanswered for 5 s the page shows "Still loading..." at the top (`.gb-loading` in `govbot.css`, a
`role=status` added empty and filled 50 ms later, removed when the last slow answer arrives), so it is never silent. `show` writes `value` into `el` as text, adds a "Source" button after it, picks the
`ref` itself and uses `label`, else the element's `data-label`, else the value, as the label.

### The source checker

The host keeps a ledger per page load: every row it handed over and every `show` (a Reload starts
a new one, so the drawer describes what is on screen). The tab's "Check sources" toggle outlines
each shown point and lists rows that were received but never shown with a source, and shown rows
whose `_source` can't be read. **`govbot dash check` is advisory. The sandbox is the fence.** The
check reads text and gives an early, plain-worded warning; it is not a proof, and a clean result
means "nothing found". A name built at run time (`globalThis["RTC" + "PeerConnection"]`) gets past
it. The sandbox, the CSPs, the token and the navigation hook are what hold, and nothing here depends
on the check finding every trick.

`govbot dash check <folder> [--catalogs FILE] [--json]` checks a dashboard before it is listed.

- **Manifest:** `schemas/govbot.dashboard.schema.json` is the one statement of the rules; the
  command evaluates that file (and prints its `x-message` sentences). Three rules a schema cannot
  say are in the command: `id` equals the folder name, `entry` is a file in the folder, and each
  catalog id is in the registry.
- **Registry:** with no flag the command uses the `catalogs/data.json` compiled into the `govbot`
  binary at build time (so it works from any folder, and a Desktop's bundled `govbot` knows the
  catalogs of its own release); `--catalogs FILE` overrides it. A build that had no
  `catalogs/data.json`, or a file that cannot be read, is an error (`no-registry`), never a pass.
  The registry's `x-govbot.types` are used too: `govbot.query("cat", { type: "x" })` with a type
  the catalog lacks is `bad-type`.
- **SDK:** `govbot.js` equals the copy this govbot embeds (line endings aside) and the entry page
  loads it.
- **Code:** read from the text, comments and strings included (they cannot be told apart from
  code by a scan, and a hiding trick aims at exactly that). Errors: `fetch(`, `XMLHttpRequest`,
  `WebSocket`, `EventSource`, `sendBeacon`, `importScripts`, `prefetch`/`preconnect`/`prerender`
  (`uses-network`); `RTCPeerConnection`, `RTCDataChannel`, `WebTransport` in any file of the folder
  (`uses-webrtc`, read as the host reads it: see section 3); any
  `http(s)://` or `//host` address, or one built as `"https://" + host` (XML namespaces aside);
  hand-written `postMessage` or `window.parent`; navigation: `window.open`, `window["location"]`,
  `top`/`parent` access, `navigation.navigate`, `http-equiv=refresh` in any case or set by script,
  and the page's own `location` assigned, called or indexed; a `govbot.query` for a catalog
  `dashboard.json` does not declare. `location` is read as code, with its scope: a variable of your
  own called `location`, declared inside a function (as `var`, `let`, `const` or a parameter) or
  with `let`/`const`, is fine, but a top-level `var location`, or a `var` inside an `if`/`try`
  block, is the page's own and is an error. A `${...}` inside a template literal is read as code. `<!--` and a
  line-leading `-->` are comments in a classic script and not in a module, so a file that has either is
  read both ways. A bare `open(` is not flagged (the sandbox has no
  popups), so a sentence like "open (in committee)" or a method called `open` is fine. Script text
  is every `<script>` body (even one with `src`), `on...=` value and `javascript:` value, read
  whole. Scripts are found by looking for `<script` itself, so a comment, a `<noscript>`, an SVG
  `<title>` or a stray quote cannot hide one, and a body ends at its real `</script` (`"</scripts>"`
  in a string does not end it). A `javascript:` value is read as the URL parser reads it: character
  references decoded, leading control characters stripped. Entities (`&#104;`), `\u0068`, `\x68` and octal escapes are decoded before the scan; tags
  are read as a browser tokenizes them. A file with a NUL or ESC character, or a charset other
  than UTF-8, is `bad-encoding`.
  Every file in the folder is read, whatever its extension, except plain pictures, fonts, media,
  notes (`.md`, `.txt`: a copy of the guides or a `REQUEST.md` is not code), `Thumbs.db`,
  `desktop.ini` and names that start with a dot (the host serves none), unless a page names one as
  a script (`<script src>`) or a stylesheet (`<link rel=stylesheet|modulepreload>`; a favicon or
  a preloaded font is not read). A script or stylesheet the page names that is not in the folder
  is `missing-file`, and one named with a leading `/` (`/app.js`) is `absolute-path`: the folder's
  root on Mac and Linux, but on Windows the page is served from `http://govbot-dash.localhost/<id>/`
  and a path that starts with `/` leaves it and is blocked. A file that cannot be read, a folder that cannot be listed, a file over
  2 MiB, a folder over 20 MiB or 2000 files, a link or a pipe is an error, not a skip, and links
  and pipes are never opened. At most 25 findings are kept per rule and file. UTF-16 files are
  decoded as a browser would.
  **The check catches the literal forms only.** Plain code that builds the same thing in pieces (a
  script-made `<a>` and `.click()`, `self["RTCPeer" + "Connection"]`, an address split in a way the
  scan does not join) passes; the host's guards and the CSP are the real fence.
- **Numbers** ("every number goes through `govbot.show`"), read from text, not proven: an error
  when the page calls `govbot.query` but never `govbot.show`, writes a count or total into the
  page by hand (`textContent = rows.length`), or has an element whose whole text is a bare
  number. Warnings: a number inside a sentence, a missing `<h1>`, `govbot.css` not linked, an
  `<img>` without `alt`, settings asked for without `listens`, a catalog id that is not a plain
  string.
- **Output and exit code.** Exit 0 with no errors (warnings never fail a dashboard), 1 with
  errors, 2 when the path is not a folder. `--json` prints the same JSON in every case, shaped by
  `schemas/govbot.dash.check.schema.json` (the list of `rule` names is there):
  `{ folder, id, ok, errors, warnings, findings: [{ level, rule, file?, line?, message }] }`.
  This `findings` shape is the contract for every tool that reads the check (the Desktop's Draft
  badge, the MCP `check_dashboard` tool). The text form shows control characters as `\u{..}`.

The sandbox, the content-security policy and the host are what actually hold the line, and the
check is the early, plain-worded warning. **The host must refuse every navigation of the frame away
from `govbot-dash://<id>/`** (`location`, a meta refresh, a form, a link): `sandbox="allow-scripts"`
stops popups and top navigation but not the frame navigating itself, and an address it navigates to
could carry the person's districts and issues out. `govbot dash check` passing is never a reason
for the host to relax that.

## 4. Rules for every dashboard ("the govbot way")

The full guide Claude follows is `apps/desktop/dashboards/GOVBOT_WAY.md`. In short: data only
from declared catalogs, every number shown with its source, involvement never pro or con, plain
words, say what the data does not cover, location and issues only from settings, the site's
look in light and dark, accessible.

## 5. Building with Claude

The + tab's "Create your own" has two ways in.

- **Claude Desktop** uses the govbot MCP server's tools (`actions/mcp/src/dashboards.ts`):
  `dashboard_guide` (GOVBOT_WAY.md and this file), `list_catalogs` (the registry, with whether each
  catalog is installed), `create_dashboard` (the folder from the starter, with `dashboard.json`),
  `write_dashboard_file` (one file in one dashboard's folder) and `check_dashboard` (`govbot dash
  check --json`, as the tool's answer).
- **Claude Code**: the Desktop command `dashboard_build_with_claude_code { id, name, request }`
  (`src-tauri/src/dashboards.rs`) makes the folder from the starter, and beside it
  `dashboards/.build/<id>/` with `REQUEST.md` (the person's words), `GOVBOT_WAY.md`,
  `DASHBOARDS.md` and `mcp.json` (the govbot server only). The dashboard folder holds only the
  dashboard, so `govbot dash check` never reads the guides as its code; `.build` is hidden (no
  tab, no watch, no MCP writes) and git-ignored. Then it opens a terminal in the dashboard folder
  running `claude` with a fixed prompt pointing at `../.build/<id>/`. The person's words are only
  ever in `REQUEST.md`, never on a command line.
  - Before anything is made, it refuses to start if `dashboards/.build/`, `dashboards/` or a
    folder above it (up to the home folder) has a `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`,
    `.claude/` or `.mcp.json`, in any case: a workspace cloned from someone else's repo could
    carry them. Folders are compared by their real paths and a linked workspace is walked up
    both ways; each name is also looked up as written, so the filesystem's own case folding
    decides; and a folder Govbot can't list
    refuses the start too.
  - Claude Code starts with `CLAUDE_CODE_DISABLE_CLAUDE_MDS=1`, `--setting-sources user`,
    `--strict-mcp-config --mcp-config ../.build/<id>/mcp.json`, `--add-dir ../.build/<id>`,
    `--disable-slash-commands` and `--permission-mode default`: no project settings or hooks, no
    other MCP servers, no project skills, and Claude Code asks before edits and commands unless the
    person's own allow rules say otherwise. The env var is only known to
    newer Claude Code versions; the check above is what holds on every version.
  - The launch script deletes itself as it starts, so running an old one can't skip the checks.
    When `claude` exits the window waits for Enter and closes; no shell is left at a prompt.

**File names.** What `write_dashboard_file` may write, and what the starter may hold:
- a forward-slash path inside the folder, at most 120 characters; each name only `A-Z a-z 0-9 . - _`,
  at most 64 characters, not starting or ending with `.`, and not a Windows device name (`con`,
  `nul`, `com1`, ...);
- `.html .css .js .mjs .json .svg .txt .csv` only. No Markdown: `CLAUDE.md`, `AGENTS.md`, `REQUEST.md`,
  `GOVBOT_WAY.md` and the like are instructions to a coding agent that has a shell, and they are
  also refused by name, in any case and at any depth;
- no file build tools run code from: `package.json`, `node_modules`, `deno.json`,
  `composer.json`, `nodemon.json`, `requirements.txt`, gulp/grunt/jake files, and names
  ending `.config` or `-config` (or `.conf`, `-conf`) then `.js`/`.mjs`/`.json`;
- no links or hard links on the way; at most 1 MB a file, 10 MB and 500 files and folders a
  dashboard;
- `dashboard.json`, in any spelling, must parse, have the folder's `id`, and an `entry` that follows
  these rules.

**The Draft label.** A dashboard's tab shows "Draft" until `govbot dash check <folder> --json`
answers `ok: true` (no errors; warnings don't count). A govbot without `dash check`, or an answer in
another shape, is a Draft too. The check reads the catalog registry built into govbot, so the Desktop and
the MCP server pass no `--catalogs`. The Desktop command `dashboard_check { id }` returns `{ ran, ok, errors,
warnings, findings, message }`; `ran` is false when the check didn't answer, and `message` says why.

**The folder watch.** Desktop polls `<workspace>/dashboards/` twice a second and emits the Tauri
event `dashboard-changed { id }` once a dashboard's folder has changed (a file added, changed or
removed, or the folder made or deleted) and then stayed the same for one more poll, so a save of
several files is one event. The tab for `id` reloads its frame and runs the check again. Hidden
names and links are not followed.
