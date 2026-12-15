#!/usr/bin/env python3
"""Rebuild catalog.json's repo list from actions/pipeline-manager/jurisdictions.yml.

    python3 scripts/build_catalog.py           # rewrite catalog.json
    python3 scripts/build_catalog.py --check   # exit 1 if catalog.json is out of date

catalog.json is the machine-readable directory llms.txt points AI assistants to. Since
the 2026-11 repo reorg a jurisdiction can have several data repos: its old repo (moved to
govbot-history for most states; still in govbot-data for the ones running there) and one
repo per session with its own pair. A finished session with its own archive repo
(actions/pipeline-manager/archive-repos.json, read from the govbot-archive org) is listed
there instead of in its pair or the old repo. The written fields (description, path pattern,
bill fields) are kept as they are; only the repo fields are generated.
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


def render(doc):
    return json.dumps(doc, indent=2, ensure_ascii=False) + "\n"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    current = json.loads(CATALOG.read_text())
    config = yaml.safe_load(JURISDICTIONS.read_text())
    text = render(build(current, config, archive_map(ARCHIVE)))
    if args.check:
        if CATALOG.read_text() != text:
            sys.exit("catalog.json is out of date: run python3 scripts/build_catalog.py")
        print("catalog.json matches jurisdictions.yml and archive-repos.json")
        return
    CATALOG.write_text(text)
    print("wrote catalog.json")


if __name__ == "__main__":
    main()
