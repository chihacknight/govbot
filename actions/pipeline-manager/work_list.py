#!/usr/bin/env python3
"""
The P2P work list, from jurisdictions.yml and volunteers.yml.

    python3 work_list.py build [-o work.json] [--now 2026-12-05T00:00:00Z] [--sequence N]

One job per session pair that has at least one volunteer delegated to it: the pair's state,
session and scrapers (jurisdictions.yml), the digest-pinned image and limits (volunteers.yml,
`jobs:` overrides per pair), the delegated volunteer keys and the state's source hosts (the only
hosts land spot-checks bill pages on). The output is the payload that
govbot signs and publishes (`govbot sign sign --type work work.json`); its shape is
schemas/govbot.p2p.work.schema.json. Offline: reads the two files, writes JSON.

The sequence defaults to the issue time in Unix seconds, so a later build is always higher (a
worker refuses a lower sequence as a rollback).
"""

import argparse
import base64
import datetime
import importlib.util
import json
import re
import sys
from pathlib import Path

import yaml

HERE = Path(__file__).resolve().parent
VOLUNTEERS = HERE / "volunteers.yml"
DIGEST = re.compile(r"^[^\s@]+@sha256:[0-9a-f]{64}$")
KEY = re.compile(r"^ed25519:[A-Za-z0-9+/]{43}=$")
HOST = re.compile(r"^[a-z0-9.-]*\.[a-z0-9.-]*$")  # same rule as govbot's host_ok
LIMITS = ("timeout_minutes", "cpus", "memory_mb", "max_disk_mb", "rpm")
# The image whose digest volunteers.yml pins. A pair on any other image (a test build) is not
# offered to volunteers until its own digest is pinned here.
PINNED_FROM = "openstates/scrapers:latest"
# CA scrapes through MySQL (actions/scrape/scrape-ca.sh), not the plain image: not for volunteers.
NOT_FOR_VOLUNTEERS = {"ca"}
MAX_VALIDITY_HOURS = 7 * 24  # govbot refuses a work list valid for longer (signing.rs max_validity)


def _load(name):
    spec = importlib.util.spec_from_file_location(name, HERE / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


jurisdictions = _load("jurisdictions")


class ConfigError(SystemExit):
    pass


def _check_key(key, who):
    if not KEY.match(str(key)) or len(base64.b64decode(key[len("ed25519:"):])) != 32:
        raise ConfigError(f"❌ {who}: key must be ed25519:<base64 of 32 bytes>")


def build(config, volunteers, now, sequence=None):
    """The work list payload (a dict). Raises ConfigError on anything it can't stand behind."""
    pairs, _ = jurisdictions.load_pairs(config)
    by_key = {p["key"]: p for p in pairs}
    if not DIGEST.match(str(volunteers.get("image", ""))):
        raise ConfigError("❌ volunteers.yml: image must be pinned by digest (name@sha256:...)")
    hours = volunteers.get("validity_hours")
    if not isinstance(hours, int) or not 1 <= hours <= MAX_VALIDITY_HOURS:
        raise ConfigError(f"❌ volunteers.yml: validity_hours must be 1..{MAX_VALIDITY_HOURS}")
    defaults = volunteers.get("job_defaults") or {}
    missing = [k for k in LIMITS if k not in defaults]
    if missing:
        raise ConfigError(f"❌ volunteers.yml: job_defaults needs {missing}")
    overrides = volunteers.get("jobs") or {}
    for key, o in overrides.items():
        if key not in by_key:
            raise ConfigError(f"❌ volunteers.yml jobs: {key} is not a session pair in jurisdictions.yml")
        unknown = set(o or {}) - set(LIMITS)
        if unknown:
            raise ConfigError(f"❌ volunteers.yml jobs.{key}: unknown fields {sorted(unknown)}")

    source_hosts = volunteers.get("source_hosts") or {}
    for st, hosts in source_hosts.items():
        if not hosts or any(not isinstance(h, str) or len(h) > 253 or not HOST.match(h) for h in hosts):
            raise ConfigError(f"❌ volunteers.yml source_hosts.{st}: a list of lowercase host names")

    delegates, seen_keys = {}, set()
    for v in volunteers.get("volunteers") or []:
        who = f"volunteer {v.get('name')!r}"
        _check_key(v.get("key", ""), who)
        if v["key"] in seen_keys:
            raise ConfigError(f"❌ {who}: the same key is listed twice")
        seen_keys.add(v["key"])
        for key in v.get("jobs") or []:
            pair = by_key.get(key)
            if not pair:
                raise ConfigError(f"❌ {who}: {key} is not a session pair in jurisdictions.yml")
            if pair["state"] in NOT_FOR_VOLUNTEERS:
                raise ConfigError(f"❌ {who}: {key} can't run on a volunteer machine (needs more than the image)")
            if pair["settings"]["docker_image"] != PINNED_FROM:
                raise ConfigError(f"❌ {who}: {key} runs {pair['settings']['docker_image']}, not the pinned {PINNED_FROM}")
            if pair["state"] not in source_hosts:
                raise ConfigError(f"❌ {who}: {key} needs source_hosts.{pair['state']} (the legislature's hosts land spot-checks)")
            delegates.setdefault(key, set()).add(v["key"])

    jobs = []
    for key in sorted(delegates):
        pair = by_key[key]
        limits = {**defaults, **(overrides.get(key) or {})}
        jobs.append({
            "id": key,
            "state": pair["state"],
            "session": pair["session"],
            "scrapers": str(pair["settings"]["scrapers"]).split(),
            "image": volunteers["image"],
            "platform": volunteers["platform"],
            **{k: limits[k] for k in LIMITS},
            "delegates": sorted(delegates[key]),
            "source_hosts": sorted(set(source_hosts[pair["state"]])),
        })
    now = now.astimezone(datetime.timezone.utc).replace(microsecond=0)
    return {
        "version": 1,
        "subject": "work",
        "sequence": int(sequence if sequence is not None else now.timestamp()),
        "issued_at": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "expires_at": (now + datetime.timedelta(hours=hours)).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "jobs": jobs,
    }


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("command", choices=["build"])
    ap.add_argument("-c", "--config", default=str(jurisdictions.CONFIG))
    ap.add_argument("-v", "--volunteers", default=str(VOLUNTEERS))
    ap.add_argument("-o", "--out", help="write here instead of stdout")
    ap.add_argument("--now", help="issue time, ISO 8601 (default: now); for reproducible builds")
    ap.add_argument("--sequence", type=int, help="default: the issue time in Unix seconds")
    args = ap.parse_args(argv)
    now = (datetime.datetime.fromisoformat(args.now.replace("Z", "+00:00")) if args.now
           else datetime.datetime.now(datetime.timezone.utc))
    work = build(yaml.safe_load(Path(args.config).read_text()),
                 yaml.safe_load(Path(args.volunteers).read_text()), now, args.sequence)
    text = json.dumps(work, indent=2) + "\n"
    if args.out:
        Path(args.out).write_text(text)
        print(f"✓ {len(work['jobs'])} jobs, sequence {work['sequence']}, expires {work['expires_at']} → {args.out}",
              file=sys.stderr)
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
