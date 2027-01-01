# Building a dashboard the govbot way

You are building a Govbot dashboard: a small web page that runs inside Govbot Desktop and shows
government data from this computer. Govbot's promise is **Audit Your Government** with data you
can trust, and **Govbot always gives you the source.** Every rule below protects that promise.
The exact message format is in `DASHBOARDS.md`; use `govbot.js`, never raw messages.

## Data

1. **Only use catalogs.** Read data with `govbot.query(catalog, request)`. Name every catalog you
   use in `dashboard.json` under `catalogs`. Call `list_catalogs` to see what exists.
2. **No network, no navigation.** No `fetch`, `XMLHttpRequest`, `WebSocket`, WebRTC, CDN scripts,
   web fonts or remote images, and the page never opens a window, changes `location` or
   refreshes to another address. They are blocked, and `check_dashboard` fails on them (even the
   words in a comment). Put every file in the folder.
3. **Missing data is a catalog request, not a scrape.** If what the person wants is not in any
   catalog, build what you can, say plainly what is missing, and tell them they can request a
   catalog from the + tab.

## Sources

4. **Every number, row and chart point is shown with `govbot.show(el, value, rows)`**, passing
   the rows it came from. That is what makes the source button work. A number without its rows
   is a bug.
5. Never write a source link, an "official record" label or a citation by hand. The host makes
   them from the rows.
6. Show when the data is from and what the copy holds: `catalog.fetched_at` or `modified`, and `catalog.coverage.holds` ("Bills and votes from 3 repositories"), from the query result.

## Fairness and words

7. **Involvement, never pro or con.** Count what people did (sponsored, voted, missed). Do not
   label a vote good or bad, and do not guess anyone's position or motive.
8. **Donors are "linked by name"**, never "bought" or "owned".
9. **Say what you can't see.** If a catalog is missing a session, a chamber or votes, say so on
   the page instead of showing a zero.
10. Plain, short words. No jargon without a one-line explanation. No em dashes.

## The person

11. Location and issues come only from `govbot.settings()` (and the `settings` event), and only
    if `dashboard.json` lists them under `listens`. **Never ask for an address**, store it or show it.
12. If a setting is missing, show a short line pointing to For You to set it.

## Look

13. Use `govbot.css` (shipped with the starter). It follows the app's light and dark themes; react
    to the `theme` event.
14. Accessible: real headings, labels on inputs and buttons, text contrast of at least 4.5:1,
    every chart also readable as a table or text, works with the keyboard.
15. Call `govbot.resize()` after rendering if your height changes.

## Finish

16. Keep `dashboard.json` accurate: `name`, a one-line `description`, `catalogs`, `listens`.
17. Run `check_dashboard` and fix everything it reports. The tab shows "Draft" until it passes.
