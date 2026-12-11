#!/usr/bin/env bash
# Copy a job's results from the intake service (actions/p2p-intake) into the local intake layout
# that `govbot contribute land --intake DIR` reads: results/<job>/<keyid>/<sha>.json + blobs/<sha>.tgz.
# A result whose tarball isn't uploaded yet is skipped (a later pull picks it up).
# Usage: LAND_TOKEN=... p2p-intake-pull.sh <intake-url> <job-id> <dir>
set -euo pipefail
URL="${1%/}"; JOB="$2"; DIR="$3"
[[ "$JOB" =~ ^[a-z0-9][a-z0-9._-]*$ ]] || { echo "bad job id" >&2; exit 1; }
: "${LAND_TOKEN:?set LAND_TOKEN}"
# https only, except to this machine (wrangler dev).
PROTO=(--proto =https)
[[ "$URL" =~ ^http://(127\.0\.0\.1|localhost)(:[0-9]+)?$ ]] && PROTO=()
# The token goes to curl on stdin-like config, never on its command line (ps would show it).
get() { curl -fsS "${PROTO[@]}" -K <(printf 'header = "Authorization: Bearer %s"\n' "$LAND_TOKEN") "$@"; }

cursor=""
while :; do
  page="$(get "$URL/v1/results?job=$JOB${cursor:+&cursor=$cursor}")"
  while read -r key; do
    # results/<job>/<keyid>/<sha>.json: rebuild every path from checked parts, never from the listing.
    [[ "$key" =~ ^results/$JOB/([0-9a-f]{64})/([0-9a-f]{64})\.json$ ]] || continue
    keyid="${BASH_REMATCH[1]}"; sha="${BASH_REMATCH[2]}"
    mkdir -p "$DIR/results/$JOB/$keyid" "$DIR/blobs"
    if [ ! -f "$DIR/blobs/$sha.tgz" ] && ! get "$URL/v1/blobs/$sha" -o "$DIR/blobs/$sha.tgz.part"; then
      rm -f "$DIR/blobs/$sha.tgz.part"; echo "tarball not uploaded yet: $sha (skipped)" >&2; continue
    fi
    [ -f "$DIR/blobs/$sha.tgz.part" ] && mv "$DIR/blobs/$sha.tgz.part" "$DIR/blobs/$sha.tgz"
    get "$URL/v1/results/$JOB/$keyid/$sha.json" -o "$DIR/results/$JOB/$keyid/$sha.json"
    echo "$DIR/results/$JOB/$keyid/$sha.json"
  done < <(jq -r '.results[]' <<<"$page")
  cursor="$(jq -r '.cursor // empty' <<<"$page")"
  [ -n "$cursor" ] || break
  cursor="$(jq -rn --arg c "$cursor" '$c|@uri')"
done
