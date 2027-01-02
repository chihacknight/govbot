#!/usr/bin/env bash
# Run in the data repo. Exit 0 when the repo has no bills yet (a new session's repo before its first format, as
# fl-2025 on 2027-01-01): prints one line, writes zero counts and no-bills=true to $GITHUB_OUTPUT and a line to
# $GITHUB_STEP_SUMMARY. Exit 1 when it has bills, writing nothing. Any other failure also reads as "has bills",
# so extraction runs as it always has. The glob is main.py's own check.
set -uo pipefail
if compgen -G "country:us/state:*/sessions/*/bills/*" > /dev/null; then
  exit 1
fi
echo "ℹ️ No bills in this repo yet (its first format hasn't run): nothing to extract."
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  for out in extracted-now total-bills already-processed unavailable errors; do
    echo "$out=0" >> "$GITHUB_OUTPUT"
  done
  echo "no-bills=true" >> "$GITHUB_OUTPUT"
fi
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  echo "ℹ️ **No bills in this repo yet** (its first format hasn't run): nothing to extract." >> "$GITHUB_STEP_SUMMARY"
fi
exit 0
