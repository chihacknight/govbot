#!/usr/bin/env bash
# P2P scraping POC, end to end on one machine, no GitHub Actions:
# publisher keys + signed work list -> volunteer init + `contribute run --once` (Docker, limits,
# signed result into a local intake folder) -> publisher `contribute land` (signature, delegation,
# hash, shape, shrink guard, spot check) -> a ready-to-commit _data/<st>/ tree.
#
# Usage: p2p-poc.sh [ROOT] [EXISTING_DATA_DIR]
#   ROOT               scratch folder (default /srv/p2p/poc); wiped first
#   EXISTING_DATA_DIR  the scraper repo's current _data/<st>/ (lost bills, edits, replays, source
#                      hosts); without it land runs with --first-scrape
# Env: GOVBOT (binary, default govbot), JOB_STATE/JOB_SESSION (default ar 2027), RPM (default 60),
#      SOURCE_HOSTS (legislature hosts the spot check may fetch, default www.arkleg.state.ar.us),
#      SPOT_CHECKS (default 5). Needs Docker. Linux: also reports bytes through docker0.
set -euo pipefail
ROOT="${1:-/srv/p2p/poc}"
EXISTING="${2:-}"
G="${GOVBOT:-govbot}"
ST="${JOB_STATE:-ar}"; SESSION="${JOB_SESSION:-2027}"
IMAGE="openstates/scrapers@sha256:b192aca2dea6fb7f9de0317cb45a7e3bacd558f841a42ed6069b29fc8a6c3b27"

rm -rf "$ROOT"; mkdir -p "$ROOT"; cd "$ROOT"

echo "== publisher: key, keyring, signed work list"
"$G" sign keygen --dir publisher --name publisher >/dev/null
"$G" sign trust --keyring keyring.json --public publisher/publisher.pub --role work --note "govbot publisher (POC)" >/dev/null

echo "== volunteer: worker key"
"$G" contribute init --home worker
WORKER_PUB="$(cat worker/worker.pub)"

NOW="$(date -u +%Y-%m-%dT%H:%M:%SZ)"; EXP="$(date -u -d '+1 day' +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u -v+1d +%Y-%m-%dT%H:%M:%SZ)"
cat > work.json <<JSON
{
  "version": 1, "subject": "work", "sequence": 1, "issued_at": "$NOW", "expires_at": "$EXP",
  "jobs": [{
    "id": "$ST-$SESSION", "state": "$ST", "session": "$SESSION", "scrapers": ["bills"],
    "image": "$IMAGE", "platform": "linux/amd64",
    "timeout_minutes": 60, "cpus": 1, "memory_mb": 2048, "max_disk_mb": 2000, "rpm": ${RPM:-60},
    "delegates": ["$WORKER_PUB"],
    "source_hosts": [$(printf '"%s",' ${SOURCE_HOSTS:-www.arkleg.state.ar.us} | sed 's/,$//')]
  }]
}
JSON
"$G" sign sign --key publisher/publisher.key --type work work.json > work.signed.json

echo "== volunteer: contribute run --once"
NET0="$(cat /sys/class/net/docker0/statistics/tx_bytes 2>/dev/null || echo 0)"
NET1="$(cat /sys/class/net/docker0/statistics/rx_bytes 2>/dev/null || echo 0)"
T0=$(date +%s)
"$G" contribute run --once --home worker --work work.signed.json --keyring keyring.json --intake intake | tee run.json
T1=$(date +%s)
echo "docker0: $(( $(cat /sys/class/net/docker0/statistics/tx_bytes 2>/dev/null || echo 0) - NET0 )) bytes into containers, $(( $(cat /sys/class/net/docker0/statistics/rx_bytes 2>/dev/null || echo 0) - NET1 )) out; wall $((T1-T0)) s" | tee net.txt

echo "== publisher: contribute land"
RESULT="$(ls intake/results/*/*/*.json | head -1)"
BASELINE=(--first-scrape)
[ -n "$EXISTING" ] && BASELINE=(--existing "$EXISTING")
set +e
"$G" contribute land "$RESULT" --intake intake --work work.signed.json --keyring keyring.json \
  "${BASELINE[@]}" --out land --spot-checks "${SPOT_CHECKS:-5}"
CODE=$?
set -e
echo "land exit $CODE (0 land, 2 hold, 1 reject, 3 could not check); tree: $ROOT/land/_data/$ST"
du -sh worker intake land 2>/dev/null
exit $CODE
