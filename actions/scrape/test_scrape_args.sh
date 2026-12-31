#!/usr/bin/env bash
# Offline test for scrape.sh's session / scrapers arguments (repo reorg steps 4 and 4b).
# A fake `docker` on PATH records each command, writes bill files into the mounted
# _data folder, and prints an os-update style report, so nothing touches the network.
# Needs bash, jq, awk, tar. Run: bash actions/scrape/test_scrape_args.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT; echo "tmp: $TMP"
fails=0

mkdir -p "$TMP/bin"
cat > "$TMP/bin/docker" <<'FAKE'
#!/usr/bin/env bash
# fake docker: `pull` succeeds; `run` logs its arguments after the image name.
# FAKE_PULL=refused: every pull is refused, as ghcr.io does without the Read role.
# FAKE_IMAGE=cached: the image is already on this machine.
refused() { echo "Error response from daemon: Head \"https://ghcr.io/v2/x/manifests/y\": denied" >&2; }
case "$1" in
  pull) [ "${FAKE_PULL:-}" = refused ] && { refused; exit 1; }; exit 0 ;;
  image) [ "${FAKE_PULL:-}" != refused ] || [ "${FAKE_IMAGE:-}" = cached ]; exit ;;
esac
# `run` pulls an image that isn't here by itself, and is refused the same way.
[ "${FAKE_PULL:-}" = refused ] && [ "${FAKE_IMAGE:-}" != cached ] && { refused; exit 125; }
shift  # run
host_data=""; args=()
while [ $# -gt 0 ]; do
  case "$1" in
    -v) [ -z "$host_data" ] && host_data="${2%%:*}"; shift 2 ;;
    --dns|-e) shift 2 ;;
    *) args+=("$1"); shift ;;
  esac
done
# args: image state scraper... ; drop the image
echo "${args[*]:1}" >> "$FAKE_DOCKER_LOG"
st="${args[1]}"
mkdir -p "$host_data/$st"
for ((i = 1; i <= ${FAKE_BILLS:-3}; i++)); do echo "{\"identifier\": \"HB $i\"}" > "$host_data/$st/bill_$i.json"; done
# A stale block first (an earlier attempt's report), then the real one.
cat <<REPORT
$st (scrape)
bills scrape:
  duration:  0:00:01
  objects:
    bill: 100
    vote_event: 100
$st (scrape)
REPORT
has_votes=no
for a in "${args[@]:2}"; do [ "$a" = "votes" ] && has_votes=yes; done
# A big state's log: many scraper WARNING lines (FAKE_WARNINGS of them).
for ((w = 1; w <= ${FAKE_WARNINGS:-0}; w++)); do
  echo "21:35:56 WARNING openstates: Skipping HB $w https://www.example.gov/legislation/bills/2025/hb$w, No title found"
done
echo "bills scrape:"
echo "  duration:  0:00:02"
echo "  objects:"
echo "    bill: 3"
echo "    vote_event: 2"
if [ "$has_votes" = yes ]; then
  echo "votes scrape:"
  echo "  duration:  0:00:01"
  echo "  objects:"
  echo "    vote_event: 5"
fi
exit "${FAKE_RUN_EXIT:-0}"
FAKE
chmod +x "$TMP/bin/docker"
# No 20 s wait between attempts; the auto-save's own sleeps stay real.
printf '#!/usr/bin/env bash\n[ "$1" = 20 ] || exec /bin/sleep "$@"\n' > "$TMP/bin/sleep"
chmod +x "$TMP/bin/sleep"

run_case() {  # <name> <state> <session> <scrapers> -> sets RC, ARGS, SUMMARY
  local d="$TMP/$1"; mkdir -p "$d/work" "$d/out"
  export FAKE_DOCKER_LOG="$d/docker.log"; : > "$FAKE_DOCKER_LOG"
  : > "$d/github_env"
  PATH="$TMP/bin:$PATH" SCRAPE_AUTOSAVE_INTERVAL=100000 GITHUB_ENV="$d/github_env" \
    bash "$HERE/scrape.sh" "$2" openstates/scrapers:latest "$d/work" "$d/out" '{}' main "$3" "$4" \
    > "$d/stdout.log" 2>&1
  RC=$?
  ARGS="$(cat "$FAKE_DOCKER_LOG")"
  SUMMARY="$d/out/scrape-summary.json"
  REPLACED="$(sed -n 's/^SCRAPE_REPLACED_DATA=//p' "$d/github_env")"
}

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

echo "no session, no scrapers (today's behaviour)"
run_case default wy "" ""
expect "exit 0" "$RC" 0
expect "docker args" "$ARGS" "wy bills --scrape --fastmode"
expect "summary session" "$(jq -r .session "$SUMMARY")" ""
expect "summary scrapers" "$(jq -r .scrapers "$SUMMARY")" "bills"
expect "bill count from the last report block" "$(jq .objects.bill "$SUMMARY")" 3
expect "vote_event count" "$(jq .objects.vote_event "$SUMMARY")" 2
expect "SCRAPE_REPLACED_DATA (the commit step merges exact)" "$REPLACED" true
expect "warning history written (a clean log used to end the script first)" \
  "$(jq -r 'keys|length' "$TMP/default/out/.windycivi/warning_history.json" 2>/dev/null)" 1

echo "a scrape that saved nothing leaves _data as checked out, and says so"
export FAKE_BILLS=0
run_case empty wy "" ""
unset FAKE_BILLS
expect "no SCRAPE_REPLACED_DATA (exact would undo pushes made during the run)" "$REPLACED" ""

echo "a big log (NY, CA, WI: far more than a pipe's 64 KB of warnings)"
# scrape.sh runs under pipefail: "echo \$ALL | head -10" made echo die of SIGPIPE on a log
# this size, which ended the script before the summary and warning history were written.
export FAKE_WARNINGS=3000
run_case big ny 2025-2026 ""
unset FAKE_WARNINGS
expect "exit 0" "$RC" 0
expect "summary written" "$(jq -r .warning_count "$SUMMARY" 2>/dev/null)" 3000
expect "warning history written" "$(jq -r '.[].warning_count' "$TMP/big/out/.windycivi/warning_history.json" 2>/dev/null)" 3000
expect "three sample warnings" "$(jq -r '.[].sample_warnings|length' "$TMP/big/out/.windycivi/warning_history.json" 2>/dev/null)" 3
expect "duration is one value, no \"unknown\" tacked on" "$(jq -r .duration "$SUMMARY" 2>/dev/null)" "0:00:01"

echo "session + bills votes (TX 90R)"
run_case tx tx 90R "bills votes"
expect "exit 0" "$RC" 0
expect "session= after each scraper" "$ARGS" "tx bills session=90R votes session=90R --scrape --fastmode"
expect "summary session" "$(jq -r .session "$SUMMARY")" "90R"
expect "summary scrapers" "$(jq -r .scrapers "$SUMMARY")" "bills votes"
expect "bill count" "$(jq .objects.bill "$SUMMARY")" 3
expect "vote_events summed over both scrapers" "$(jq .objects.vote_event "$SUMMARY")" 7
expect "3 bill files saved" "$(find "$TMP/tx/out/_data/tx" -name 'bill_*.json' | wc -l | tr -d ' ')" 3

echo "session id with an underscore (GA 2025_26)"
run_case ga ga 2025_26 ""
expect "docker args" "$ARGS" "ga bills session=2025_26 --scrape --fastmode"

echo "NH keeps its no-fastmode rule"
run_case nh nh 2026 ""
expect "docker args" "$ARGS" "nh bills session=2026 --scrape"

echo "AZ has no fastmode either (its session switch re-GETs a cached URL)"
run_case az az 58th-1st-regular ""
expect "docker args" "$ARGS" "az bills session=58th-1st-regular --scrape"

echo "WI and AK have no fastmode (their sites answer 429 to unthrottled requests)"
echo "  WI also runs at 40 RPM with 60 s retry waits (429s after ~230-260 requests in 5 minutes)"
run_case wi wi 2025 ""
expect "docker args" "$ARGS" "wi bills session=2025 --scrape --rpm 40 --retry_wait 60"
run_case ak ak 34 ""
expect "docker args" "$ARGS" "ak bills session=34 --scrape"

echo "VA with no session: no special case any more (its old two-session repo has moved)"
run_case va-plain va "" ""
expect "docker args" "$ARGS" "va bills --scrape --fastmode"

echo "VA with a session and its csv_bills scraper (jurisdictions.yml)"
run_case va-2027 va 2027 "csv_bills"
expect "docker args" "$ARGS" "va csv_bills session=2027 --scrape --fastmode"

# The last word on whether the job is red: action.yml's own step, run on a case's results
# with the nightly release's older data in place, as the steps before it leave it.
awk '/- name: Fail action if scrape failed/ { on = 1; next }
     on && /^    - name:/ { exit }
     on && body { sub(/^        /, ""); print }
     on && /^      run: \|/ { body = 1 }' "$HERE/action.yml" |
  sed 's/\${{ inputs.state }}/ma/g' > "$TMP/fail_step.sh"
job_result() {  # <case name> -> green or red
  local d="$TMP/$1"
  [ -f "$d/out/scrape-snapshot-nightly.tgz" ] || echo "older data" > "$d/out/scrape-snapshot-nightly.tgz"
  if env GITHUB_WORKSPACE="$d/out" bash "$TMP/fail_step.sh" > "$d/fail_step.log" 2>&1; then echo green; else echo red; fi
}
expect "the step was found in action.yml" "$(grep -c 'exit 1' "$TMP/fail_step.sh" | sed 's/^[1-9][0-9]*$/yes/')" yes

echo "the image can't be pulled and isn't on this machine: no scrape ran, so the job is red"
export FAKE_PULL=refused
run_case no-image ma 194th "bills votes"
expect "exit 1" "$RC" 1
expect "no scrape" "$ARGS" ""
expect "failure type" "$(jq -r .failure_type "$SUMMARY")" "I1_NO_IMAGE"
expect "the reason is in the summary" "$(jq -r .error_summary "$SUMMARY" | grep -c 'could not pull openstates/scrapers:latest.*denied')" 1
expect "not called a block by the state's site" "$(jq -r .is_active_block "$SUMMARY")" false
expect "job, with the nightly release's older data" "$(job_result no-image)" red

echo "the image can't be pulled but is on this machine: it is used (MA on Ida, before the login)"
export FAKE_IMAGE=cached
run_case cached-image ma 194th "bills votes"
unset FAKE_PULL FAKE_IMAGE
expect "exit 0" "$RC" 0
expect "one scrape" "$ARGS" "ma bills session=194th votes session=194th --scrape --fastmode"
expect "failure type" "$(jq -r .failure_type "$SUMMARY")" "NONE"
expect "a warning says so" "$(grep -c '^::warning.*could not pull' "$TMP/cached-image/stdout.log")" 1
expect "job" "$(job_result cached-image)" green

echo "a failed scrape with the image in hand still falls back to older data"
export FAKE_BILLS=0 FAKE_RUN_EXIT=1
run_case scrape-failed ma 194th ""
unset FAKE_BILLS FAKE_RUN_EXIT
expect "exit 1" "$RC" 1
expect "job" "$(job_result scrape-failed)" green

echo "unsafe values are refused before docker runs"
run_case bad-session tx '90R;rm -rf /' ""
expect "exit 1" "$RC" 1
expect "no docker run" "$ARGS" ""
run_case bad-scrapers tx 90R 'bills $(id)'
expect "exit 1" "$RC" 1
expect "no docker run" "$ARGS" ""

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
