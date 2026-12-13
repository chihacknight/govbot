# Chicago City Council legislation

Chicago City Council bills, votes and actions for the 2023-2027 term, in the same
layout govbot uses for the states. Rebuilt every night by the
[Chicago Council Nightly](https://github.com/chihacknight/govbot/blob/main/.github/workflows/chi-council-nightly.yml)
workflow in govbot.

## Where it comes from

- **[DataMade](https://datamade.us/) and [Councilmatic](https://chicago.councilmatic.org/).**
  DataMade's [chicago-council-scrapers](https://github.com/datamade/chicago-council-scrapers)
  collect the council's bills, sponsors, actions and roll-call votes and publish a
  nightly database. This repo is that data, reshaped. All the collecting work is theirs.
- **The Office of the City Clerk.** The underlying records are the Clerk's, from
  Chicago Legistar. Each bill links to its page in the Clerk's
  [eLMS](https://chicityclerkelms.chicago.gov/) when it has one, and to Legistar otherwise.
- **City of Chicago Data Portal.** Ward boundaries come from the
  [Wards (2023 map)](https://data.cityofchicago.org/d/p293-wvbd) dataset.

## Layout

```
country:us/state:il/place:chicago/sessions/2023-2027/bills/<ID>/
    metadata.json          bill, sponsors, sources, Clerk matter id
    action_logs.jsonl      one line per action
    vote_event_logs.jsonl  one line per vote, with each alderperson's vote
lookup/chicago-wards.geojson   the 50 wards, each with its alderperson
lookup/chicago-alders.json     ward -> name, photo, OCD id
```

Files follow govbot's `vote_event_log` and `action_log` schemas. Votes name the
alderperson's OCD person id when the name matches the member seated that day.

## Don't edit by hand

Every night the bills folder is rebuilt from the source, so manual edits are lost.
To fix the data, fix it at the source (the Clerk or DataMade) or fix
`scripts/build_chi_council.py` in govbot.

`.source-stamp` records which DataMade file the data was built from.
