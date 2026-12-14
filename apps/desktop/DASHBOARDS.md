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

## 1a. The shell: tabs, gear, listing

The header reads: **For You | Explore | one tab per installed dashboard | +**, and a **gear**
(`aria-label` "Settings") on the right that opens Settings. Tabs show the manifest `name`.

- **Listing.** The host command `dashboards_list` reads `<workspace>/dashboards/*/dashboard.json`
  and returns `{ dashboards: [{ id, name, version, description, icon }], problems: [{ folder, message }] }`.
  A folder is a tab only if `id` equals the folder name exactly (no trimming) and matches the id
  rule, is not reserved, and `name` is present, at most 40 characters and not a built-in tab name
  (For You, Explore, Settings). Anything else goes to `problems`, which the **+** tab shows as
  "Dashboards that can't be used". Folders are untrusted: linked folders and a `dashboard.json`
  that is not a plain file of at most 64 KiB are refused, control and bidi characters are removed
  from text, and the read runs off the main thread. The listing only reads those text fields; `entry`,
  `bridge` and `catalogs` are checked by `govbot dash check`, which the host runs before it shows a
  dashboard. `icon` is passed along but not drawn yet.
- **Tab menu.** Each installed tab has a small menu: Reload (re-reads the list), Open folder
  (`dashboard_folder`, id-checked), Check sources (the section 3 toggle) and Remove. Arrow keys,
  Home, End and Escape work. Remove is not built yet and deletes nothing.
- **+ tab.** "Create your own" (a text box and Create) and "Browse" (the registry's dashboards).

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
dashboards that listen), `theme` (`"light"`/`"dark"`).

### The source checker

The host keeps a ledger per dashboard: every row it handed over and every `show`. The tab's
"Check sources" toggle outlines each shown point and lists rows that were received but never
shown with a source. `govbot dash check <folder>` checks a dashboard before it is listed: a valid
manifest, declared catalogs exist, `govbot.js` is the shipped version, no `fetch`/`XMLHttpRequest`/
`WebSocket`/`EventSource`/remote URLs, and every rendered number goes through `govbot.show`.

## 4. Rules for every dashboard ("the govbot way")

The full guide Claude follows is `apps/desktop/dashboards/GOVBOT_WAY.md`. In short: data only
from declared catalogs, every number shown with its source, involvement never pro or con, plain
words, say what the data does not cover, location and issues only from settings, the site's
look in light and dark, accessible.
