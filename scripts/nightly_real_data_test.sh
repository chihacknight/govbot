#!/usr/bin/env bash
#
# The nightly real-data test (.github/workflows/test-nightly.yml): the govbot on PATH
# clones real repos, and `govbot logs` prints valid JSON for every data repo we publish.
#
# usage: nightly_real_data_test.sh clone|logs     (in the folder that gets govbot_data/)
#
# Disk: `govbot clone all` takes every bill's PDFs and 50 commits of history, more than
# the runner's 85 GB free, so it died with "No space left on device" most days from
# 2026-12-03. `clone` now uses `govbot clone` itself for two small states, and
# clone_data_repos.sh (the site build's) for the rest: one commit each, without files/,
# which `govbot logs` never reads. All 172 repos take 18 GB (2027-01-01).
set -euo pipefail

SAMPLE=(vi wy)
here=$(cd "$(dirname "$0")" && pwd)
repos=govbot_data/repos

# Every data repo govbot knows: "<owner>/<name> <folder> required|optional <state>".
# A state's first repo is required; the others may be listed before they are created.
data_repos() {
  govbot clone --list --json --no-sizes \
    | jq -r '.locales[] | .code as $c | .repos | to_entries[]
             | "\(.value.repo) \(.value.folder) \(if .key == 0 then "required" else "optional" end) \($c)"'
}

clone() {
  local list bad=0 state folder need
  list=$(data_repos)
  govbot clone "${SAMPLE[@]}"
  for state in "${SAMPLE[@]}"; do
    while read -r _ folder need _; do
      [ -d "$repos/$folder/.git" ] && continue
      if [ "$need" = optional ]; then echo "::warning::govbot clone $state left no $folder"; continue; fi
      echo "::error::govbot clone $state left no $folder"; bad=1
    done < <(awk -v s="$state" '$4 == s' <<< "$list")
  done
  [ "$bad" = 0 ] || exit 1

  # It reports each repo that doesn't clone, and always exits 0. (It says "the site".)
  awk -v s=" ${SAMPLE[*]} " 'index(s, " " $4 " ") == 0 { print $1, $2, $3 }' <<< "$list" \
    | bash "$here/clone_data_repos.sh" "$repos"
  while read -r _ folder need _; do
    [ "$need" = optional ] || [ -d "$repos/$folder" ] || { echo "::error::required repo $folder didn't clone"; bad=1; }
  done <<< "$list"
  [ "$bad" = 0 ] || exit 1
  echo "$(find "$repos" -mindepth 1 -maxdepth 1 -type d | wc -l) repos cloned"
}

# stdout must be one JSON object per line. stderr is kept apart and must be empty: a
# warning there is a fault in our data or in govbot, such as a bill with votes but no
# metadata.json. (Read together, such a warning was reported as "Invalid JSON".)
logs() {
  local out=govbot_data/nightly-logs.jsonl err=govbot_data/nightly-logs.err
  if ! govbot logs --limit 10 > "$out" 2> "$err"; then
    echo "::error::govbot logs failed"; head -20 "$err"; exit 1
  fi
  python3 - "$out" <<'PY'
import json, sys
n = 0
for n, line in enumerate(open(sys.argv[1], encoding="utf-8"), 1):
    try:
        ok = isinstance(json.loads(line), dict)
    except ValueError:
        ok = False
    if not ok:
        sys.exit(f"::error::govbot logs line {n} isn't a JSON object: {line[:500]}")
if n == 0:
    sys.exit("::error::govbot logs printed nothing")
print(f"{n} log entries, all valid JSON")
PY
  if [ -s "$err" ]; then
    echo "::error::govbot logs warned $(wc -l < "$err") times, first: $(head -1 "$err")"; head -50 "$err"; exit 1
  fi
  head -3 "$out"
}

case "${1:-}" in
  clone|logs) "$1" ;;
  *) echo "usage: $0 clone|logs" >&2; exit 2 ;;
esac
