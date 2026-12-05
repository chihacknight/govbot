#!/usr/bin/env bash
# Copy a job's results from the intake service (actions/p2p-intake) into the local intake layout
# that `govbot contribute land --intake DIR` reads: results/<job>/<sha>.json + blobs/<sha>.tgz.
# Usage: LAND_TOKEN=... p2p-intake-pull.sh <intake-url> <job-id> <dir>
set -euo pipefail
URL="${1%/}"; JOB="$2"; DIR="$3"
[[ "$JOB" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || { echo "bad job id" >&2; exit 1; }
AUTH=(-H "Authorization: Bearer ${LAND_TOKEN:?set LAND_TOKEN}")
mkdir -p "$DIR/results/$JOB" "$DIR/blobs"
curl -fsS "${AUTH[@]}" "$URL/v1/results?job=$JOB" | jq -r '.results[]' | while read -r key; do
  sha="$(basename "$key" .json)"
  [[ "$sha" =~ ^[0-9a-f]{64}$ ]] || continue
  curl -fsS "${AUTH[@]}" "$URL/v1/$key" -o "$DIR/results/$JOB/$sha.json"
  curl -fsS "${AUTH[@]}" "$URL/v1/blobs/$sha" -o "$DIR/blobs/$sha.tgz" || echo "no blob yet for $sha" >&2
  echo "$DIR/results/$JOB/$sha.json"
done
