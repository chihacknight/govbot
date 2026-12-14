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
- `kind: git`: the app clones `repos` like legislation today. `kind: live`: only the Rust host
  fetches it, from `distribution[].accessURL`, and saves the result with its fetch time and the
  URL it came from. Dashboards only ever read the saved copy.
- `types`: the record types `query` accepts for this catalog (section 3).
- `needs_key`: the name of a key the person saves in Settings (today only `fec`). Keys never reach
  a dashboard and never appear in a saved file or an error.
- CI validates the file against the vendored Project Open Data v1.1 schema and checks `x-govbot`.

## 3. The bridge

A dashboard runs in `<iframe sandbox="allow-scripts">` served from `govbot-dash://<id>/` with
`default-src govbot-dash://<id>; script-src govbot-dash://<id> 'unsafe-inline'; style-src govbot-dash://<id> 'unsafe-inline'; img-src govbot-dash://<id> data:; connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'`
(`<id>` is the dashboard's own id, so one dashboard cannot load another's scripts).
It has no network, no same-origin access and no Tauri IPC. It talks to the host only with
`postMessage`, through `govbot.js` (ship it in every dashboard; never hand-roll the messages).

What the host must also do, because `dash check` reads text and cannot promise anything about what a
browser runs:

- Serve every text file with `Content-Type: ...; charset=utf-8` and `X-Content-Type-Options: nosniff`,
  so the browser reads the same text the check read (the check rejects other charsets and NUL/ESC bytes).
- Block WebRTC (`webrtc 'block'` in the webview's policy, or turn it off where the webview allows):
  `connect-src 'none'` does not cover it. Turn off DNS prefetch and preconnect too: in WebView2 a
  `<link rel=dns-prefetch|preconnect>` is not stopped by the CSP, and script can build one.
- Refuse every navigation of the frame away from `govbot-dash://<id>/` (see the end of this section).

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
| `query` | `catalog`, `request: { type, filter?, sort?, limit?, offset? }` | `{ rows, total, catalog: { id, modified, fetched_at, coverage } }` |
| `settings` | none | `{ location?: { state, districts: [{ ocd, kind, name }] }, issues?: [{ slug, label }] }` |
| `show` | `ref`, `rows: [_id]`, `label` | `{}` |
| `open-sources` | `ref` | `{}` (the host opens its Sources drawer) |
| `resize` | `height` | `{}` |

- `query`: `catalog` must be in the manifest and installed, and `request.type` must be in that
  catalog's `types`; otherwise the error code is `not-declared`, `not-installed` or `bad-type`.
  `filter` is an object of field to value (equality) or `{ "contains": text }`; `limit` defaults to
  100 and is capped at 1000. Every row carries `_id` (host-assigned, stable for the session) and
  `_source` (a `Citation`: `{ repo, commit, path, source_url }`, as in `politicians/audit.ts`).
- Dates and coverage. `hello`'s `updated` is when the copy on this computer last changed (ISO).
  A query's `modified` is the data's own date (`null` when the data has none, as for executive
  orders) and `fetched_at` is when a live copy was fetched. `coverage` is `{ part, holds, stale }`:
  `part` is legislation's `current` (this term) or `archive` (else `null`), `holds` says in words
  what the copy holds, `stale` is a live copy past its refresh time. A dashboard that shows when
  its data is from shows `coverage.holds` with it ("This term's bills only"), as the Sources
  drawer does.
- `settings`: only the keys the manifest `listens` to. Location is districts only. **The address
  is never sent, stored or logged.**
- `show`: marks a data point on screen. `ref` is a dashboard-chosen string, `rows` are the `_id`s
  the point was computed from, `label` says what it is ("Votes on housing: 41"). The host builds
  the Sources section from its own copy of those rows, so a dashboard cannot invent a source or
  an "Official record" label.
- Other codes a call can fail with: `not-now` (`open-sources` answers it unless it follows a click
  in the dashboard, which is what `govbot.js`'s Source button is), `busy` (too many queries at
  once: try again), `too-many-rows` (the page has read too many distinct records: reload it),
  `unknown-ref` and `unknown-row` (a `ref` or row the host never saw), `failed`. The host's own
  section on the bridge lists every limit.

Events: `settings` (when location or issues change, same shape as the `settings` result, only to
dashboards that listen), `theme` (`"light"`/`"dark"`), `check` (`{ on: boolean }`, when the tab's
"Check sources" toggle changes; `govbot.css` outlines every point that went through `govbot.show`).

`govbot.js` (version 1) gives a dashboard `query(catalog, request)`, `settings()`, `show(el, value,
rows, label?)`, `openSources(ref)`, `resize(height?)`, `hello()`, `on(event, fn)` and `info` (the
`hello` result). Each call returns a promise that rejects with an `Error` whose `code` is the
host's error code, or `timeout` (no answer in 10 s), `no-host` (not inside Govbot) or
`bad-request`. `show` writes `value` into `el` as text, adds a "Source" button after it, picks the
`ref` itself and uses `label`, else the element's `data-label`, else the value, as the label.

### The source checker

The host keeps a ledger per dashboard: every row it handed over and every `show`. The tab's
"Check sources" toggle outlines each shown point and lists rows that were received but never
shown with a source. `govbot dash check <folder> [--catalogs FILE] [--json]` checks a dashboard before it is listed.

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
  `WebSocket`, `EventSource`, `sendBeacon`, `importScripts`, WebRTC, WebTransport; any `http(s)://`
  or `//host` address (XML namespaces aside); hand-written `postMessage` or `window.parent`;
  navigation: `window.open`, `location` changes, `top`/`parent` access, `navigation.navigate`, a
  meta refresh; a `govbot.query` for a catalog `dashboard.json` does not declare. A bare `open(` or
  `location` counts only in script text (a script, an `on...=` attribute, a `javascript:` address),
  so a sentence or a `data-location` attribute is fine; a variable of your own called `location`
  or `open` declared inside a function (or with `let`/`const`) is fine too, but a top-level
  `var location` is the page's own `location` and is an error. Entities (`&#104;`) and `\u0068`
  escapes are decoded before the scan. A file with a NUL or ESC character, or a charset other
  than UTF-8, is `bad-encoding`.
  Every file in the folder is read, whatever its extension, except plain pictures, fonts, media and
  notes (`.md`, `.txt`: a copy of the guides or a `REQUEST.md` is not code) unless a page names one
  as a script (`<script src>`) or a stylesheet (`<link rel=stylesheet|modulepreload>`; a favicon or
  a preloaded font is not read). A file that cannot be read, is over 2 MiB, is a link or a pipe is an
  error, not a skip, and links and pipes are never opened. UTF-16 files are decoded as a browser would.
  **The check catches the literal forms only.** Plain code that builds the same thing in pieces (a
  script-made `<a>` and `.click()`, `location` reached through a variable, an address split in a way
  the scan does not join) passes; the host's navigation guard and the CSP are the real fence.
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
