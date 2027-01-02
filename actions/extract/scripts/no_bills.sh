#!/usr/bin/env bash
# Run in the data repo, after the pull. Has this repo any bills? The glob is main.py's own check.
# - Bills: exit 1, writing nothing; extraction runs as it always has. Any other failure also reads as "has bills".
# - No bills and never formatted (no sha in .windycivi/last-processed-sha): a new session's repo before its first
#   format, as fl-2025 on 2027-01-01. Exit 0: one ℹ️ line, zero counts and no-bills=true to $GITHUB_OUTPUT, a line
#   to $GITHUB_STEP_SUMMARY. The step ends green and the save step skips.
# - No bills but format HAS run: something filed every bill elsewhere (a wrong session id sends them all to
#   .windycivi/errors/wrong_session/). Exit 2: an ::error, the same outputs (so the save step skips), and the
#   caller fails the step, red as it was before this script.
# "Never formatted" is actions/format/marker.sh's rule (the marker holds no sha, whitespace ignored), repeated here
# because this action doesn't load format's files; test_first_night checks the two agree.
set -uo pipefail
if compgen -G "country:us/state:*/sessions/*/bills/*" > /dev/null; then
  exit 1
fi
MARKER_SHA=$({ tr -d '[:space:]' < .windycivi/last-processed-sha; } 2>/dev/null || true)
outputs() {
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    for out in extracted-now total-bills already-processed unavailable errors; do
      echo "$out=0" >> "$GITHUB_OUTPUT"
    done
    echo "no-bills=true" >> "$GITHUB_OUTPUT"
  fi
}
summary() { if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then echo "$1" >> "$GITHUB_STEP_SUMMARY"; fi; }
if [ -z "$MARKER_SHA" ]; then
  echo "ℹ️ No bills in this repo yet (its first format hasn't run): nothing to extract."
  outputs
  summary "ℹ️ **No bills in this repo yet** (its first format hasn't run): nothing to extract."
  exit 0
fi
# The title "No bills" is matched exactly by the state-auditor (#731): change it only with them.
echo "::error title=No bills::Format has run (${MARKER_SHA:0:7}) but this repo has no bills: check .windycivi/errors/ (a wrong session id files every bill under wrong_session/)."
outputs
summary "❌ **No bills, though format has run** (\`${MARKER_SHA:0:7}\`): check \`.windycivi/errors/\`."
exit 2
