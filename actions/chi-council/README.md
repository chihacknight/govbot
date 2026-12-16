# Chicago City Council data

Chicago City Council bills, votes and actions for the 2023-2027 term and each later
term (2027-2031 once DataMade has its bills), in the same layout govbot uses for the
states: one session folder per term. Rebuilt every night by the
[Chicago Council Nightly](https://github.com/chihacknight/govbot/blob/main/.github/workflows/chi-council-nightly.yml)
workflow in govbot.

## Where it comes from

- **[DataMade](https://datamade.us/) and [Councilmatic](https://chicago.councilmatic.org/).**
  DataMade's [chicago-council-scrapers](https://github.com/datamade/chicago-council-scrapers)
  collect the council's bills, sponsors, actions and roll-call votes and publish a
  nightly database. This is that data, reshaped. All the collecting work is theirs.
- **The Office of the City Clerk.** The underlying records are the Clerk's,
  in the Clerk's [eLMS](https://chicityclerkelms.chicago.gov/). Each bill links to its eLMS page when
  it has one, and to the Clerk's other record pages otherwise.
- **City of Chicago Data Portal.** Ward boundaries come from the
  [Wards (2023 map)](https://data.cityofchicago.org/d/p293-wvbd) dataset. Each night the
  alderpersons are also checked against the city's
  [Ward Offices](https://data.cityofchicago.org/d/htai-wnw4) list, and any ward that differs is
  reported in the workflow run (the roster itself still comes from DataMade). When a ward's term
  has ended and DataMade doesn't have the next one yet (as when a new council is seated), the
  roster keeps the last alderperson, with that term's end, and the run warns about each such ward.

## Layout

One zip, `chi-data.zip` on the `chi-data` release, unpacked into Govbot's data folder:

```
repos/chi-legislation/country:us/state:il/place:chicago/sessions/<term>/bills/<ID>/
    metadata.json          bill, sponsors, sources, Clerk matter id
    action_logs.jsonl      one line per action
    vote_event_logs.jsonl  one line per vote, with each alderperson's vote
wards/chicago.geojson      the 50 wards, each with its alderperson
roster/chi.json           the alderpersons, in Govbot's roster format, with when
                           each took the seat (empty when the records can't say) and
                           the end of the term
```

Files follow govbot's `vote_event_log` and `action_log` schemas. Votes name the
alderperson's OCD person id when the name matches the member seated that day.

## Don't edit by hand

Every night the whole file is rebuilt from the source, so manual edits are lost.
To fix the data, fix it at the source (the Clerk or DataMade) or fix
`scripts/build_chi_council.py` in govbot.

