#!/usr/bin/env python3
"""Check the data catalog registry catalogs/data.json.

1. It must satisfy the vendored Project Open Data v1.1 schema (schemas/pod-v1.1), with the
   schemas' $refs resolved from those files, never the network.
2. Its x-govbot extension must follow apps/desktop/DASHBOARDS.md section 2.

    python3 scripts/check_catalogs.py     # exit 0 when ok, 1 with a list of problems
"""
import json
import re
import sys
from pathlib import Path

from jsonschema import Draft4Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT4

ROOT = Path(__file__).resolve().parent.parent
CATALOG_FILE = ROOT / "catalogs" / "data.json"
ROOT_CATALOG_FILE = ROOT / "catalog.json"
SCHEMA_DIR = ROOT / "schemas" / "pod-v1.1"
SCHEMA_FILES = ["catalog", "dataset", "distribution", "organization", "vcard"]

ID_RE = re.compile(r"^[a-z0-9][a-z0-9-]{0,62}$")
TYPE_RE = re.compile(r"^[a-z][a-z0-9_-]*$")
REPO_RE = re.compile(r"^[^/\s]+/[^/\s]+$")
KINDS = ["git", "zip", "live"]
KEYS = ["fec"]
ALLOWED = {"kind", "types", "repos", "earlier_repos", "coverage", "x-filesystem-path", "size_bytes", "needs_key", "ttl_hours"}
COVERAGES = ["current-session", "earlier-sessions"]
REQUIRED_IDS = ["chi-council", "federal-executive-orders", "fec-donors", "il-elections"]
# The schema lists these as required, but the POD v1.1 spec (DCAT-US) requires them of US federal
# agencies only (https://resources.data.gov/resources/dcat-us/#bureauCode), which Govbot is not.
# They are dropped from `required` in memory; the vendored file stays as published.
FEDERAL_ONLY = {"bureauCode", "programCode"}


def load_registry():
    """A referencing Registry holding the vendored schemas under their own ids."""
    reg = Registry()
    for name in SCHEMA_FILES:
        schema = json.loads((SCHEMA_DIR / f"{name}.json").read_text())
        if name == "dataset":
            schema["required"] = [r for r in schema["required"] if r not in FEDERAL_ONLY]
        res = Resource.from_contents(schema, default_specification=DRAFT4)
        reg = reg.with_resource(schema["id"].rstrip("#"), res)
    return reg


def load_catalog():
    return json.loads(CATALOG_FILE.read_text())


def path_of(error):
    return "$" + "".join(f"[{p!r}]" if isinstance(p, str) else f"[{p}]" for p in error.absolute_path)


def schema_errors(registry, catalog=None):
    """Every POD v1.1 schema error, as 'path: message'."""
    catalog = load_catalog() if catalog is None else catalog
    schema = json.loads((SCHEMA_DIR / "catalog.json").read_text())
    validator = Draft4Validator(schema, registry=registry)
    errors = sorted(validator.iter_errors(catalog), key=lambda e: list(map(str, e.absolute_path)))
    return [f"schema {path_of(e)}: {e.message}" for e in errors]


def is_url(v):
    return isinstance(v, str) and v.startswith(("http://", "https://"))


def is_int(v):
    return isinstance(v, int) and not isinstance(v, bool)


def url_problems(ds, where):
    out = []

    def check(value, label):
        if not is_url(value):
            out.append(f"{where}: {label} must start with http:// or https:// (got {value!r})")

    if "landingPage" in ds:
        check(ds["landingPage"], "landingPage")
    for i, ref in enumerate(ds.get("references") or []):
        check(ref, f"references[{i}]")
    for i, dist in enumerate(ds.get("distribution") or []):
        if not isinstance(dist, dict):
            continue
        for f in ("accessURL", "downloadURL", "describedBy"):
            if f in dist:
                check(dist[f], f"distribution[{i}].{f}")
    return out


def has_https(ds, fields):
    for dist in ds.get("distribution") or []:
        if isinstance(dist, dict) and any(
            isinstance(dist.get(f), str) and dist[f].startswith("https://") for f in fields
        ):
            return True
    return False


def govbot_problems(ds, where):
    x = ds.get("x-govbot")
    if not isinstance(x, dict):
        return [f"{where}: x-govbot must be present and an object"]
    out = []
    kind = x.get("kind")
    if kind not in KINDS:
        out.append(f"{where}: x-govbot.kind must be one of {KINDS} (got {kind!r})")
    extra = sorted(set(x) - ALLOWED)
    if extra:
        out.append(f"{where}: x-govbot has unknown keys {extra}")
    types = x.get("types")
    if not isinstance(types, list) or not types:
        out.append(f"{where}: x-govbot.types must be a non-empty list")
    else:
        if not all(isinstance(t, str) and TYPE_RE.match(t) for t in types):
            out.append(f"{where}: x-govbot.types must be strings matching {TYPE_RE.pattern}")
        elif len(set(types)) != len(types):
            out.append(f"{where}: x-govbot.types has duplicates")
    repos = x.get("repos")
    if kind == "git":
        if not isinstance(repos, list) or not repos or not all(
            isinstance(r, str) and REPO_RE.match(r) for r in repos
        ):
            out.append(f"{where}: kind git needs a non-empty x-govbot.repos list of 'owner/name' strings")
    elif "repos" in x:
        out.append(f"{where}: x-govbot.repos only belongs on kind git")
    earlier = x.get("earlier_repos")
    if earlier is not None:
        if kind != "git":
            out.append(f"{where}: x-govbot.earlier_repos only belongs on kind git")
        elif not isinstance(earlier, list) or not earlier or not all(isinstance(r, str) and REPO_RE.match(r) for r in earlier):
            out.append(f"{where}: x-govbot.earlier_repos must be a non-empty list of 'owner/name' strings")
        elif set(earlier) & set(repos or []):
            out.append(f"{where}: x-govbot.earlier_repos can't repeat a repo from repos")
    if "coverage" in x:
        if x["coverage"] not in COVERAGES:
            out.append(f"{where}: x-govbot.coverage must be one of {COVERAGES}")
        if kind != "git":
            out.append(f"{where}: x-govbot.coverage only belongs on kind git")
    if kind == "zip" and not has_https(ds, ["downloadURL"]):
        out.append(f"{where}: kind zip needs a distribution with an https downloadURL")
    if kind == "live" and not has_https(ds, ["accessURL", "downloadURL"]):
        out.append(f"{where}: kind live needs a distribution with an https accessURL or downloadURL")
    if "needs_key" in x:
        if x["needs_key"] not in KEYS:
            out.append(f"{where}: x-govbot.needs_key must be one of {KEYS}")
        if kind != "live":
            out.append(f"{where}: x-govbot.needs_key only belongs on kind live")
    if "ttl_hours" in x:
        if not is_int(x["ttl_hours"]) or x["ttl_hours"] <= 0:
            out.append(f"{where}: x-govbot.ttl_hours must be a positive integer")
        if kind != "live":
            out.append(f"{where}: x-govbot.ttl_hours only belongs on kind live")
    if "size_bytes" in x and (not is_int(x["size_bytes"]) or x["size_bytes"] < 0):
        out.append(f"{where}: x-govbot.size_bytes must be a non-negative integer")
    return out


def problems(registry, catalog, root_catalog=None):
    """Every problem with the registry: schema errors first, then the x-govbot rules."""
    out = schema_errors(registry, catalog)
    root_catalog = json.loads(ROOT_CATALOG_FILE.read_text()) if root_catalog is None else root_catalog
    datasets = catalog.get("dataset")
    if not isinstance(datasets, list):
        return out + ["catalog has no dataset list"]
    seen = {}
    for i, ds in enumerate(datasets):
        if not isinstance(ds, dict):
            continue
        ident = ds.get("identifier")
        where = f"dataset[{i}] {ident}"
        if not isinstance(ident, str) or not ID_RE.match(ident):
            out.append(f"{where}: identifier must match {ID_RE.pattern}")
        elif ident in seen:
            out.append(f"{where}: duplicate identifier (also dataset[{seen[ident]}])")
        else:
            seen[ident] = i
        out += govbot_problems(ds, where)
        out += url_problems(ds, where)
    by_id = {d["identifier"]: d for d in datasets if isinstance(d, dict) and isinstance(d.get("identifier"), str)}
    codes = {f"legislation-{j['code']}" for j in root_catalog.get("jurisdictions", [])}
    for ident in sorted(i for i in by_id if i.startswith("legislation-") and i not in codes):
        out.append(f"{ident}: no jurisdiction {ident.removeprefix('legislation-')!r} in catalog.json")
    for j in root_catalog.get("jurisdictions", []):
        ident = f"legislation-{j['code']}"
        ds = by_id.get(ident)
        if ds is None:
            out.append(f"missing dataset {ident}")
            continue
        x = ds.get("x-govbot")
        if not isinstance(x, dict):
            continue
        # The current session's repos; a place with none yet has only its earlier sessions.
        current = [r["repo"] for r in j["repos"] if r["status"] in ("live", "session")]
        want = current or [r["repo"] for r in j["repos"]]
        coverage = "current-session" if current else "earlier-sessions"
        if x.get("coverage") != coverage:
            out.append(f"{ident}: x-govbot.coverage must be {coverage!r} (got {x.get('coverage')!r})")
        if x.get("kind") != "git":
            out.append(f"{ident}: kind must be git")
        if x.get("repos") != want:
            out.append(f"{ident}: x-govbot.repos {x.get('repos')!r} must equal catalog.json's live and session repos {want!r}")
    for ident in REQUIRED_IDS:
        if ident not in by_id:
            out.append(f"missing required dataset {ident}")
    return out


def main():
    catalog = load_catalog()
    found = problems(load_registry(), catalog)
    if found:
        print(f"catalogs/data.json: {len(found)} problem(s)")
        for p in found:
            print(f"  - {p}")
        return 1
    print(f"ok: catalogs/data.json, {len(catalog['dataset'])} datasets")
    return 0


if __name__ == "__main__":
    sys.exit(main())
