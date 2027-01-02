#!/usr/bin/env bash
# Offline test for action.yml's "Compute cache day stamp" step: scrapers that put an API key in
# their URLs must not use the Actions cache. Runs the step's own script and KEY_IN_URL list, taken
# from action.yml. Run: bash actions/scrape/test_scrape_cache_keys.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
A="$HERE/action.yml"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
fails=0
expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

# The step's script, and its KEY_IN_URL list, exactly as action.yml has them.
awk '
  $0 == "    - name: Compute cache day stamp" { on = 1; next }
  on && /^    - name:/ { exit }
  on && body { sub(/^        /, ""); print }
  on && /^      run: \|/ { body = 1 }' "$A" > "$TMP/step.sh"
awk '
  $0 == "    - name: Compute cache day stamp" { on = 1; next }
  on && /^    - name:/ { exit }
  on && list && !/^          [^ ]/ { exit }
  on && list { sub(/^          /, ""); print }
  on && /^        KEY_IN_URL: \|/ { list = 1 }' "$A" > "$TMP/list"
[ -s "$TMP/step.sh" ] && [ -s "$TMP/list" ] || { echo "✗ the step or its KEY_IN_URL list is missing from action.yml"; exit 1; }
CACHE_IF="$(grep -A1 -F -- "- name: Cache scrapes (best-effort)" "$A" | sed -n 's/^ *if: //p')"

run() {  # <state> <scrapers> -> prints the step's use= output; its log in $TMP/log
  : > "$TMP/out"
  (STATE="$1" SCRAPE_SCRAPERS="$2" KEY_IN_URL="$(cat "$TMP/list")" GITHUB_OUTPUT="$TMP/out" \
    bash -eo pipefail "$TMP/step.sh") > "$TMP/log" 2>&1 || echo "step failed" >> "$TMP/out"
  sed -n 's/^use=//p' "$TMP/out"
}

echo "The list in action.yml"
expect "names ny and usa:events" "$(tr '\n' ' ' < "$TMP/list")" "ny usa:events "
expect "the cache step runs only when the stamp step says use=true" "$CACHE_IF" \
  "inputs.use-scrape-cache != 'true' && steps.cache-stamp.outputs.use == 'true'"

echo "No cache"
expect "ny, bills (empty scrapers = bills)" "$(run ny "")" false
expect "the log says why" "$(grep -c 'No Actions cache for this scrape: ny puts an API key' "$TMP/log")" 1
expect "ny, bills events" "$(run ny "bills events")" false
expect "usa, events" "$(run usa "events")" false
expect "usa, bills events" "$(run usa "bills events")" false

echo "Cache as before"
expect "usa, bills" "$(run usa "bills")" true
expect "usa, empty scrapers" "$(run usa "")" true
expect "usa, a scraper whose name only contains events" "$(run usa "bills committee_events")" true
expect "nj, csv_bills" "$(run nj "csv_bills")" true
expect "dc (key in a header)" "$(run dc "")" true
expect "in (key in a header)" "$(run in "bills")" true
expect "nyx is not ny" "$(run nyx "")" true
expect "the day stamp is still written" "$(run tx "" >/dev/null; grep -c '^day=[0-9]\{4\}-[0-9][0-9]-[0-9][0-9]$' "$TMP/out")" 1

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "$fails failed"; exit 1; fi
