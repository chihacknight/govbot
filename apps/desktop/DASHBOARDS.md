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
`default-src govbot-dash:; script-src govbot-dash: 'unsafe-inline'; style-src govbot-dash: 'unsafe-inline'; img-src govbot-dash: data:; connect-src 'none'; frame-src 'none'; form-action 'none'`.
It has no network, no same-origin access and no Tauri IPC. It talks to the host only with
`postMessage`, through `govbot.js` (ship it in every dashboard; never hand-roll the messages).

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
| `hello` | `bridge: 1` | `{ dashboard: id, catalogs: [{ id, installed, modified, fetched_at }], theme: "light"\|"dark", listens }` |
| `query` | `catalog`, `request: { type, filter?, sort?, limit?, offset? }` | `{ rows, total, catalog: { id, modified, fetched_at } }` |
| `settings` | none | `{ location?: { state, districts: [{ ocd, kind, name }] }, issues?: [{ slug, label }] }` |
| `show` | `ref`, `rows: [_id]`, `label` | `{}` |
| `open-sources` | `ref` | `{}` (the host opens its Sources drawer) |
| `resize` | `height` | `{}` |

- `query`: `catalog` must be in the manifest and installed, and `request.type` must be in that
  catalog's `types`; otherwise the error code is `not-declared`, `not-installed` or `bad-type`.
  `filter` is an object of field to value (equality) or `{ "contains": text }`; `limit` defaults to
  100 and is capped at 1000. Every row carries `_id` (host-assigned, stable for the session) and
  `_source` (a `Citation`: `{ repo, commit, path, source_url }`, as in `politicians/audit.ts`).
- `settings`: only the keys the manifest `listens` to. Location is districts only. **The address
  is never sent, stored or logged.**
- `show`: marks a data point on screen. `ref` is a dashboard-chosen string, `rows` are the `_id`s
  the point was computed from, `label` says what it is ("Votes on housing: 41"). The host builds
  the Sources section from its own copy of those rows, so a dashboard cannot invent a source or
  an "Official record" label.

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
shown with a source. `govbot dash check <folder> [--catalogs catalogs/data.json] [--json]` checks a dashboard before it
is listed: a valid manifest, declared catalogs exist in the registry (a registry that cannot be
read is an error), `govbot.js` is the shipped version (byte for byte, line endings aside) and the
entry page loads it, no `fetch`/`XMLHttpRequest`/`WebSocket`/`EventSource`/`sendBeacon`/remote
URLs and no hand-written `postMessage`, a `govbot.query` only for declared catalogs, and every
rendered number goes through `govbot.show`. The last one is read from the text, not proven: an error
when the page calls `govbot.query` but never `govbot.show`, writes a count or total into the page
by hand (`textContent = rows.length`), or has an element whose whole text is a bare number; a
warning for a number inside a sentence, a missing `<h1>`, `govbot.css` not linked, an `<img>`
without `alt`, and settings asked for without `listens`. Exit code 0 when there are no errors, 1
when there are, 2 when the folder cannot be read; `--json` prints `{ ok, errors, warnings,
findings: [{ level, rule, file, line, message }] }`. The sandbox and the content-security policy
are what actually hold the line; the check is the early, plain-worded warning.

## 4. Rules for every dashboard ("the govbot way")

The full guide Claude follows is `apps/desktop/dashboards/GOVBOT_WAY.md`. In short: data only
from declared catalogs, every number shown with its source, involvement never pro or con, plain
words, say what the data does not cover, location and issues only from settings, the site's
look in light and dark, accessible.
