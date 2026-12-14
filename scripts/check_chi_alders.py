#!/usr/bin/env python3
"""Compare the Chicago alderperson roster with the city's own list, and report any ward that differs.

    python3 scripts/check_chi_alders.py --roster roster/chi.json [--portal ward-offices.json]

The city's list is the Chicago Data Portal's "Ward Offices" dataset (htai-wnw4), which the city keeps
current: one row per ward with its alderperson as "Family, Given". Without --portal it is downloaded.
The roster (roster/chi.json, built by build_chi_council.py from DataMade's database) can lag behind it,
for instance after an appointment or when a new council is seated in May 2027.

Two names agree when the family name and the first letter of the given name do, ignoring accents,
apostrophes, punctuation and Jr./Sr./II/III ("Walter R. Burnett" and "Burnett, Walter R." agree).
This only reports: it prints each difference (as a GitHub Actions warning when run there) and exits 0,
or 2 when the city's list can't be read or doesn't have 50 wards. It never edits the roster. Stdlib only.
"""
import argparse
import json
import os
import re
import sys
import unicodedata
import urllib.request
from pathlib import Path

PORTAL_URL = "https://data.cityofchicago.org/resource/htai-wnw4.json?$select=ward,alderman&$limit=100"
SUFFIXES = {"jr", "sr", "ii", "iii", "iv"}


def gh_escape(text: str) -> str:
    """A GitHub Actions workflow command's message: %, CR and LF escaped, so a name can't end the
    command early or start another."""
    return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def words(text: str) -> list[str]:
    text = unicodedata.normalize("NFKD", text).encode("ascii", "ignore").decode().lower()
    text = re.sub(r"['’`]", "", text)  # O'Shea -> oshea
    return [w for w in re.split(r"[^a-z]+", text) if w and w not in SUFFIXES]


def key(family: str, given: str) -> tuple[str, str]:
    """(family name, first letter of the given name), folded."""
    g = words(given)
    return " ".join(words(family)), g[0][0] if g else ""


def portal_key(written: str) -> tuple[str, str]:
    """The city writes "Family, Given" ("Cardona, Jr., Felix", "Rodriguez Sanchez, Rossana")."""
    family, _, given = written.partition(",")
    return key(family, given)


def compare(roster: dict, portal: list[dict]) -> list[str]:
    ours = {str(p.get("district")): p for p in roster.get("people", [])}
    city = {str(int(r["ward"])): r.get("alderman", "") for r in portal if str(r.get("ward", "")).strip().isdigit()}
    out = []
    for ward in sorted(set(ours) | set(city), key=int):
        p, c = ours.get(ward), city.get(ward)
        if p is None:
            out.append(f"Ward {ward}: the city lists {c}; the roster has no one")
        elif c is None:
            out.append(f"Ward {ward}: the roster has {p['name']}; the city lists no one")
        elif key(p.get("family", ""), p.get("given", "")) != portal_key(c):
            out.append(f"Ward {ward}: the roster has {p['name']}; the city lists {c}")
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--roster", required=True, help="roster/chi.json")
    ap.add_argument("--portal", help="the Ward Offices JSON (default: download it)")
    args = ap.parse_args()
    roster = json.loads(Path(args.roster).read_text(encoding="utf-8"))
    try:
        if args.portal:
            portal = json.loads(Path(args.portal).read_text(encoding="utf-8"))
        else:
            req = urllib.request.Request(PORTAL_URL, headers={"User-Agent": "govbot-check-chi-alders"})
            with urllib.request.urlopen(req, timeout=60) as r:
                portal = json.load(r)
    except (OSError, ValueError) as e:
        print(f"error: could not read the city's Ward Offices list: {e}", file=sys.stderr)
        return 2
    wards = {str(r.get("ward", "")).strip() for r in portal}
    if len(wards) != 50:
        print(f"error: the city's Ward Offices list has {len(wards)} wards, not 50", file=sys.stderr)
        return 2
    diffs = compare(roster, portal)
    gh = os.environ.get("GITHUB_ACTIONS") == "true"
    for d in diffs:
        print(f"::warning title=Chicago roster differs from the city's list::{gh_escape(d)}" if gh else d)
    summary = (f"{len(diffs)} ward(s) differ from the city's Ward Offices list (Data Portal htai-wnw4)." if diffs
               else "All 50 wards match the city's Ward Offices list (Data Portal htai-wnw4).")
    print(summary)
    if gh and os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write("### Chicago alderpersons vs the city's list\n\n" + summary + "\n\n" + "".join(f"- {d}\n" for d in diffs))
    return 0


if __name__ == "__main__":
    sys.exit(main())
