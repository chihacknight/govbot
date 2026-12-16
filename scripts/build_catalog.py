#!/usr/bin/env python3
"""Rebuild catalog.json's repo list from actions/pipeline-manager/jurisdictions.yml.

    python3 scripts/build_catalog.py           # rewrite catalog.json and catalogs/data.json
    python3 scripts/build_catalog.py --check   # exit 1 if either is out of date

catalog.json is the machine-readable directory llms.txt points AI assistants to. Since
the 2026-11 repo reorg a jurisdiction can have several data repos: its old repo (moved to
govbot-history for most states; still in govbot-data for the ones running there) and one
repo per session with its own pair. A finished session with its own archive repo
(actions/pipeline-manager/archive-repos.json, read from the govbot-archive org) is listed
there instead of in its pair or the old repo. The written fields (description, path pattern,
bill fields) are kept as they are; only the repo fields are generated.

It also writes catalogs/data.json, the data catalog registry Govbot Desktop's dashboards name
(apps/desktop/DASHBOARDS.md section 2): a Project Open Data v1.1 catalog with one
`legislation-<code>` dataset per jurisdiction, built from the catalog above, plus the datasets in
REGISTRY below. scripts/check_catalogs.py validates it.
"""

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import yaml  # noqa: E402
from data_repos import ARCHIVE, JURISDICTIONS, archive_map, pair_key  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
CATALOG = ROOT / "catalog.json"
REGISTRY_FILE = ROOT / "catalogs" / "data.json"
LEGISLATURES = Path(__file__).resolve().parent / "legislatures.json"
RAW = "https://raw.githubusercontent.com"


# Data Govbot reads that is not one of the legislature repos above. `download_url` is the ONE field
# that says where a copy can be downloaded: None until the location is settled (then fill it in here,
# nowhere else). `powered_by` names who did the hard scraping or publishing; credit them wherever
# this data is shown.
DATASETS = [
    {
        "id": "chicago-city-council",
        "name": "Chicago City Council",
        "kind": "city legislation (matters, actions, roll-call votes, people)",
        "covers": "every session from 2023, one per council term (2023-2027, and each later term once DataMade has its bills)",
        "official_source": {"name": "Chicago City Clerk (eLMS)",
                            "url": "https://chicityclerkelms.chicago.gov"},
        "powered_by": {"name": "DataMade (Councilmatic)",
                       "url": "https://datamade.us",
                       "project": "https://github.com/datamade/chicago-council-scrapers"},
        "layout": "country:us/state:il/place:chicago/sessions/{session_id}/bills/{bill_id}/metadata.json",
        "download_url": "https://github.com/chihacknight/govbot/releases/download/chi-data/chi-data.zip",
    },
    {
        "id": "federal-executive-orders",
        "name": "Federal executive orders",
        "kind": "presidential executive orders (title, number, date, links to the official page and PDF)",
        "covers": "the newest orders; fetched by the app from the Federal Register, not republished by Govbot",
        "official_source": {"name": "Federal Register",
                            "url": "https://www.federalregister.gov/developers/documentation/api/v1"},
        "powered_by": None,
        "download_url": None,
    },
    {
        "id": "campaign-money-fec",
        "name": "Campaign money (members of Congress)",
        "kind": "campaign receipts, PAC share and top donors, per candidate",
        "covers": "the current cycle; the Govbot Desktop app reads it live with your own FEC key, nothing is republished",
        "official_source": {"name": "Federal Election Commission (fec.gov)", "url": "https://www.fec.gov"},
        "powered_by": None,
        "api": "https://api.open.fec.gov/v1",
        "download_url": None,
    },
]


def repo_entry(full, status, sessions):
    return {
        "repo": full,
        "status": status,
        "sessions": sessions,
        "browse": f"https://github.com/{full}",
        "data_json": f"{RAW}/{full}/HEAD/data.json",
    }


def build(catalog, config, archived):
    data_org = config["orgs"]["data"]
    types = {j["code"]: j.get("type", "state") for j in catalog.get("jurisdictions", [])}
    jurisdictions = []
    for code, st in sorted(config["states"].items()):
        old = st["old_repos"]
        archive = archived.get(code, {})
        # A pair for an archived session (a catch-up) is not listed: the archive repo holds it.
        pair_ids = [str(s["id"]) for s in st.get("sessions") or [] if str(s["id"]) not in archive]
        held = [str(s) for s in old.get("sessions") or []]
        repos = [repo_entry(
            old["data"],
            "history" if old["status"] == "history" else "live",
            held or ("every session without its own repo below" if pair_ids or archive else "all"),
        )]
        if held and all(s in pair_ids or s in archive for s in held):
            # A state's one repo kept from before its move to session repos (jurisdictions.yml's
            # old_repos.sessions): the same sessions as their own repos below, as they were then.
            repos[0]["note"] = ("an earlier copy of the sessions listed, from before they moved to their own "
                                "repo below (originals on main); read them from that repo")
        repos += [repo_entry(f"{data_org}/{pair_key(code, sid)}", "session", [sid]) for sid in pair_ids]
        repos += [repo_entry(full, "archive", [sid]) for sid, full in sorted(archive.items())]
        jurisdictions.append({"code": code, "name": st["name"], "type": types.get(code, "state"),
                              "repos": repos})
    out = dict(catalog)
    out.update({
        "description": "U.S. legislation for every state, D.C., the territories, and the federal "
                       "Congress, published as ordinary public GitHub repositories: one repo per "
                       "jurisdiction for older sessions, one repo per legislative session from "
                       "2027 on, and one read-only repo per finished session in govbot-archive.",
        "canonical_org": "https://github.com/govbot-data",
        "orgs": {
            "govbot-data": "live data repos: one per legislative session, plus the old "
                           "one-repo-per-jurisdiction repos still running there",
            "govbot-history": "the old one-repo-per-jurisdiction repos, with their full git history "
                              "(sessions up to 2026)",
            "govbot-archive": "finished sessions, one read-only repo each; where a session is here, "
                              "read it here, not from the older copy in govbot-history",
        },
        "repo_naming": "Session repos: govbot-data/{code}-{session id, lower-cased} (e.g. Texas 90R "
                       "-> govbot-data/tx-90r). Finished sessions with their own archive repo: "
                       "govbot-archive/{code}-{session id, lower-cased} (e.g. Texas 891 -> "
                       "govbot-archive/tx-891). Older sessions: govbot-history/{code}-legislation-data "
                       "(e.g. Illinois -> govbot-history/il-legislation-data). Each jurisdiction's "
                       "repos[] lists its repos and which sessions each holds.",
        "repo_status": {
            "live": "updated by the scrapers",
            "history": "read-only record of earlier sessions; full git history",
            "session": "one session's own repo; it can be listed shortly before its first scrape "
                       "creates it, so a 404 means 'not created yet'",
            "archive": "a finished session's own read-only repo in govbot-archive; nothing scrapes "
                       "it any more",
        },
        "raw_file_base": RAW + "/{repo}/HEAD/{path}",
        "how_to_discover": {
            "list_sessions": "https://api.github.com/repos/{repo}/contents/country:us/state:{code}/sessions",
            "list_bills_in_session": "https://api.github.com/repos/{repo}/contents/country:us/state:{code}/sessions/{session_id}/bills",
            "list_everything_recursive": "https://api.github.com/repos/{repo}/git/trees/HEAD?recursive=1",
            "note": "{repo} is owner/name from a jurisdiction's repos[] (e.g. govbot-history/il-legislation-data).",
        },
        "jurisdictions": jurisdictions,
        "datasets": DATASETS,
        "credits": "State and federal legislation is gathered by the Open States scrapers "
                   "(https://openstates.org, Plural); Chicago City Council by DataMade's "
                   "chicago-council-scrapers, the engine behind Councilmatic (https://datamade.us), "
                   "with its ward boundaries from the City of Chicago Data Portal "
                   "(https://data.cityofchicago.org); executive orders by the Federal Register "
                   "(https://www.federalregister.gov); campaign money by the FEC (https://www.fec.gov). "
                   "Please credit them when you reuse the data.",
    })
    return out


# ---- catalogs/data.json: the data catalog registry (apps/desktop/DASHBOARDS.md section 2) ----

POD = "https://project-open-data.cio.gov/v1.1/schema"
GOVBOT = {"@type": "org:Organization", "name": "Govbot",
          "subOrganizationOf": {"@type": "org:Organization", "name": "Chi Hack Night"}}
# The contact the repo's own data.json files already name.
CONTACT = {"@type": "vcard:Contact", "fn": "Chi Hack Night", "hasEmail": "mailto:info@chihacknight.org"}
# The license the data repos' own data.json declares (schemas/ocdfiles.data.json).
CC0 = "https://creativecommons.org/publicdomain/zero/1.0/"
PUBLIC_DOMAIN_US = "https://www.usa.gov/government-works"
SOURCE = "https://github.com/chihacknight/govbot"


def dataset_by_id(key):
    return next(d for d in DATASETS if d["id"] == key)


# The datasets that are not one jurisdiction's legislation. Only facts we can point to: a field
# left out means we don't know it. Official sources come from DATASETS above, so they are written once.
def other_datasets():
    chi = dataset_by_id("chicago-city-council")
    eo = dataset_by_id("federal-executive-orders")
    fec = dataset_by_id("campaign-money-fec")
    return [
        {
            "identifier": "chi-council",
            "title": "Chicago City Council",
            "description": "Chicago City Council matters, actions, roll-call votes and members for "
                           f"{chi['covers']}, from the City Clerk's records, gathered by DataMade's "
                           "chicago-council-scrapers and packed by Govbot as one zip every night.",
            "keyword": ["chicago", "city council", "legislation", "votes", "aldermen"],
            "modified": "R/P1D",
            "accrualPeriodicity": "R/P1D",
            "publisher": GOVBOT,
            "landingPage": chi["official_source"]["url"],
            "references": [chi["powered_by"]["project"], f"{SOURCE}/releases/tag/chi-data"],
            "distribution": [{
                "@type": "dcat:Distribution",
                "title": "chi-data.zip",
                "downloadURL": chi["download_url"],
                "mediaType": "application/zip",
            }],
            "x-govbot": {
                "kind": "zip",
                "types": ["bills", "votes", "people"],
                "x-filesystem-path": "repos/chi-legislation/" + chi["layout"].replace("{session_id}", "{session}"),
            },
        },
        {
            "identifier": "federal-executive-orders",
            "title": "Federal executive orders",
            "description": "The newest presidential executive orders (number, title, signing date, "
                           "links to the official page and PDF), read live from the Federal Register "
                           "API by Govbot Desktop and saved on your computer with the time and the "
                           "query it came from. Govbot does not republish them.",
            "keyword": ["executive orders", "president", "federal register"],
            "modified": "R/P1D",
            "accrualPeriodicity": "irregular",
            "publisher": {"@type": "org:Organization", "name": "Office of the Federal Register",
                          "subOrganizationOf": {"@type": "org:Organization",
                                                "name": "National Archives and Records Administration"}},
            "license": PUBLIC_DOMAIN_US,
            "landingPage": "https://www.federalregister.gov/presidential-documents/executive-orders",
            "distribution": [{
                "@type": "dcat:Distribution",
                "title": "Federal Register API: documents",
                "accessURL": "https://www.federalregister.gov/api/v1/documents.json",
                "format": "API",
                "describedBy": eo["official_source"]["url"],
            }],
            "x-govbot": {"kind": "live", "types": ["orders"], "ttl_hours": 6},
        },
        {
            "identifier": "fec-donors",
            "title": "Campaign money for members of Congress",
            "description": "Each member of Congress's campaign totals for the cycle, the political "
                           "committees (PACs) that gave and the FEC's sums by employer, read live from "
                           "the FEC's OpenFEC API with your own api.data.gov key and saved on your "
                           "computer. Aggregates only: FEC rules bar using individual donors' names "
                           "and addresses, so none are read or saved.",
            "keyword": ["campaign finance", "fec", "donors", "pacs", "congress"],
            "modified": "R/P1D",
            "publisher": {"@type": "org:Organization", "name": "Federal Election Commission"},
            "landingPage": "https://www.fec.gov/data/",
            "distribution": [{
                "@type": "dcat:Distribution",
                "title": "OpenFEC API",
                "accessURL": fec["api"],
                "format": "API",
                "describedBy": "https://api.open.fec.gov/developers/",
            }],
            "x-govbot": {"kind": "live", "types": ["totals", "pacs", "employers"],
                         "needs_key": "fec", "ttl_hours": 168},
        },
        {
            "identifier": "il-elections",
            "title": "Illinois and Chicago elections",
            "description": "Every office on upcoming Chicago and Illinois ballots with the candidates "
                           "running for each, built by Govbot's scrape-elections action from the "
                           "Illinois State Board of Elections, the Chicago Board of Elections and "
                           "Wikipedia (which cites the State Board). A race with no confirmed "
                           "candidate links its official list instead.",
            "keyword": ["elections", "illinois", "chicago", "candidates", "ballot"],
            "modified": "R/P1D",
            "publisher": GOVBOT,
            "landingPage": "https://www.elections.il.gov/",
            "references": ["https://chicagoelections.gov/",
                           f"{SOURCE}/tree/main/actions/scrape-elections"],
            "distribution": [{
                "@type": "dcat:Distribution",
                "title": "elections.json",
                "downloadURL": "https://getgovbot.org/dashboard/elections.json",
                "mediaType": "application/json",
                "describedBy": f"{RAW}/chihacknight/govbot/main/schemas/govbot.elections.schema.json",
                "describedByType": "application/schema+json",
            }],
            "x-govbot": {"kind": "live", "types": ["races", "candidates"], "ttl_hours": 24},
        },
    ]


def daily(config, code, current_ids):
    """Whether every current repo of a jurisdiction is scraped on a schedule (all are daily crons)."""
    st = config["states"][code]
    if not current_ids:
        return bool(st.get("scrape_cron")) and st["old_repos"]["status"] != "history"
    by_id = {str(s["id"]): s for s in st.get("sessions") or []}
    return all((by_id.get(i, {}).get("schedule") or st.get("scrape_cron")) not in (None, "manual")
               for i in current_ids)


def legislation_dataset(j, config, legislatures, updated, path_pattern):
    code = j["code"]
    # The current session's repos; a place with none yet has only its earlier sessions.
    current = [r for r in j["repos"] if r["status"] in ("live", "session")] or j["repos"]
    session_ids = [s for r in current if r["status"] == "session" for s in r["sessions"]]
    only_earlier = all(r["status"] in ("history", "archive") for r in current)
    leg = legislatures.get(code)
    body = leg["name"] if leg else ("U.S. Congress" if code == "usa" else j["name"])
    scheduled = not only_earlier and daily(config, code, session_ids)
    d = {
        "identifier": f"legislation-{code}",
        "title": f"{j['name']} legislation" if code != "usa" else "U.S. Congress legislation",
        "description": f"Bills, sponsors, actions and roll-call votes from the {body}, gathered by the "
                       "Open States scrapers and published by Govbot as git repositories " + (
                           "(earlier sessions; no session after them has its own repo yet)." if only_earlier else
                           "(the current session; earlier sessions are separate repositories, listed under "
                           "distribution, and Govbot Desktop reads them too once they are downloaded)."),
        "keyword": ["legislation", "bills", "votes", j["name"]],
        "modified": "R/P1D" if scheduled else updated,
        "accrualPeriodicity": "R/P1D" if scheduled else "irregular",
        "publisher": GOVBOT,
        "license": CC0,
    }
    if leg:
        d["landingPage"] = leg["url"]
    d["references"] = [r["browse"] for r in j["repos"]]
    d["distribution"] = [{
        "@type": "dcat:Distribution",
        "title": r["repo"],
        "description": f"git repository ({r['status']})",
        "accessURL": r["browse"],
        "format": "git",
    } for r in j["repos"]]
    d["x-govbot"] = {
        "kind": "git",
        "types": ["bills", "votes", "people"],
        "repos": [r["repo"] for r in current],
        "coverage": "earlier-sessions" if only_earlier else "current-session",
        "x-filesystem-path": path_pattern.replace("{country_code}", "us").replace(
            "{jurisdiction_code}", code).replace("{session_id}", "{session}"),
    }
    return d


def build_registry(catalog, config, legislatures):
    """catalogs/data.json from the (already rebuilt) catalog.json."""
    updated = catalog["updated"]
    datasets = [legislation_dataset(j, config, legislatures, updated, catalog["path_pattern"])
                for j in catalog["jurisdictions"]]
    datasets += other_datasets()
    for d in datasets:
        d.setdefault("contactPoint", CONTACT)
        d.setdefault("accessLevel", "public")
        # POD's field order, roughly, with x-govbot last.
        order = ["identifier", "title", "description", "keyword", "modified", "accrualPeriodicity",
                 "publisher", "contactPoint", "accessLevel", "license", "landingPage", "references",
                 "distribution", "x-govbot"]
        d_sorted = {k: d[k] for k in order if k in d}
        d.clear()
        d.update(d_sorted)
    return {
        "$comment": "The data catalog registry for Govbot Desktop's dashboards (apps/desktop/DASHBOARDS.md "
                    "section 2). Generated by scripts/build_catalog.py; do not edit by hand. Checked by "
                    "scripts/check_catalogs.py against the Project Open Data v1.1 schema in schemas/pod-v1.1.",
        "@context": f"{POD}/catalog.jsonld",
        "@type": "dcat:Catalog",
        "conformsTo": POD,
        "describedBy": f"{POD}/catalog.json",
        "dataset": datasets,
    }


def render(doc):
    return json.dumps(doc, indent=2, ensure_ascii=False) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    current = json.loads(CATALOG.read_text())
    config = yaml.safe_load(JURISDICTIONS.read_text())
    built = build(current, config, archive_map(ARCHIVE))
    text = render(built)
    legislatures = json.loads(LEGISLATURES.read_text())["legislatures"]
    registry = render(build_registry(built, config, legislatures))
    if args.check:
        if CATALOG.read_text() != text:
            sys.exit("catalog.json is out of date: run python3 scripts/build_catalog.py")
        if not REGISTRY_FILE.exists() or REGISTRY_FILE.read_text() != registry:
            sys.exit("catalogs/data.json is out of date: run python3 scripts/build_catalog.py")
        print("catalog.json and catalogs/data.json match jurisdictions.yml and archive-repos.json")
        return
    CATALOG.write_text(text)
    REGISTRY_FILE.parent.mkdir(exist_ok=True)
    REGISTRY_FILE.write_text(registry)
    print("wrote catalog.json and catalogs/data.json")


if __name__ == "__main__":
    main()
