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
# FAKE_PULL=refused: every pull is refused, as ghcr.io does without the Read role; =once: only
# the first. FAKE_PULL_ERROR: what docker says. FAKE_IMAGE=cached: the image is on this machine.
refused() { echo "Error response from daemon: ${FAKE_PULL_ERROR:-error from registry: denied}" >&2; }
[ "$1" = pull ] && echo pull >> "$FAKE_DOCKER_LOG.pulls"
[ "${FAKE_PULL:-}" = once ] && [ "$(wc -l < "$FAKE_DOCKER_LOG.pulls")" -eq 1 ] && FAKE_PULL=refused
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
[ -n "${FAKE_RUN_ERROR:-}" ] && echo "$FAKE_RUN_ERROR"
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
# The waits between attempts are written down, not waited; the auto-save's own sleeps stay real.
cat > "$TMP/bin/sleep" <<'FAKE'
#!/usr/bin/env bash
case "$1" in 20|60|180|7|8) echo "$1" >> "$FAKE_DOCKER_LOG.waits" ;; *) exec /bin/sleep "$@" ;; esac
FAKE
chmod +x "$TMP/bin/sleep"

run_case() {  # <name> <state> <session> <scrapers> [image] -> sets RC, ARGS, SUMMARY
  local d="$TMP/$1"; mkdir -p "$d/work" "$d/out"
  # A checkout, as on a runner: merge_scrape.sh proves in git what it removes.
  GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
    sh -c 'git init -q -b main "$1" && git -C "$1" commit -q --allow-empty -m start' _ "$d/out"
  export FAKE_DOCKER_LOG="$d/docker.log"; : > "$FAKE_DOCKER_LOG"
  : > "$d/github_env"
  PATH="$TMP/bin:$PATH" SCRAPE_AUTOSAVE_INTERVAL=100000 GITHUB_ENV="$d/github_env" \
    bash "$HERE/scrape.sh" "$2" "${5:-openstates/scrapers:latest}" "$d/work" "$d/out" '{}' main "$3" "$4" \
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

# The job's end, with action.yml's own steps: "Fail action", the commit (to a real git repo) and
# "Fail the job if there was no Docker image", with the nightly release's older data in place.
step() {  # <name> -> its script
  awk -v name="    - name: $1" '
    $0 == name { on = 1; next }
    on && /^    - name:/ { exit }
    on && body { sub(/^        /, ""); print }
    on && /^      run: \|/ { body = 1 }' "$HERE/action.yml" |
    sed -e 's/\${{ inputs.state }}/ma/g' -e 's/\${{ inputs.branch }}/main/g' \
        -e 's/\${{ inputs.force-update }}/false/g' -e "s#\${{ github.action_path }}#$HERE#g"
}
step "Fail action if scrape failed" > "$TMP/fail.sh"
step "Commit and push scraped files" > "$TMP/commit.sh"
step "Fail the job if there was no Docker image" > "$TMP/no_image.sh"
NO_IMAGE_IF="$(grep -A1 -F -- '- name: Fail the job if there was no Docker image' "$HERE/action.yml" | sed -n 's/^ *if: //p')"
job_result() {  # <case name> -> green or red; what was pushed is in <case>/origin.git
  local d="$TMP/$1" out="$TMP/$1/out" color=green
  [ -f "$out/scrape-snapshot-nightly.tgz" ] || echo "older data" > "$out/scrape-snapshot-nightly.tgz"
  mkdir -p "$out/_data/ma"
  [ -n "$(ls -A "$out/_data/ma")" ] || echo '{"identifier": "HB 1"}' > "$out/_data/ma/bill_old.json"
  git init -q --bare -b main "$d/origin.git"
  git init -q -b main "$out" && git -C "$out" remote add origin "$d/origin.git"
  git -C "$out" -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m start
  git -C "$out" push -q origin main
  local type; type="$(sed -n 's/^SCRAPE_FAILURE_TYPE=//p' "$d/github_env")"
  local summary; summary="$(jq -r .error_summary "$SUMMARY")"
  for name in fail commit no_image; do
    # GitHub runs the last one only for this type (its `if:`, checked below).
    [ "$name" = no_image ] && [ "$type" != I1_NO_IMAGE ] && continue
    (cd "$out" && env GITHUB_WORKSPACE="$out" GITHUB_STEP_SUMMARY="$d/step_summary" SCRAPE_FAILURE_TYPE="$type" \
      SCRAPE_ERROR_SUMMARY="$summary" bash "$TMP/$name.sh") > "$d/$name.log" 2>&1 || { color=red; break; }
  done
  echo "$color"
}
pushed_type() { git -C "$TMP/$1/origin.git" show main:.windycivi/warning_history.json 2>/dev/null | jq -r '.[].failure_type'; }
summary() { jq -r .error_summary "$SUMMARY" | sed 's/ $//'; }
waits() { tr '\n' ' ' < "$TMP/$1/docker.log.waits" 2>/dev/null; }

echo "the image can't be pulled and isn't on this machine: no scrape ran, so the job is red"
export FAKE_PULL=refused
run_case no-image ma 194th "bills votes"
expect "exit 1" "$RC" 1
expect "no scrape" "$ARGS" ""
expect "three pulls" "$(wc -l < "$TMP/no-image/docker.log.pulls" | tr -d ' ')" 3
expect "waits 1 then 3 minutes, none after the last" "$(waits no-image)" "60 180 "
expect "failure type" "$(jq -r .failure_type "$SUMMARY")" "I1_NO_IMAGE"
expect "summary" "$(summary)" "could not pull openstates/scrapers:latest: error from registry: denied"
expect "errors" "$(jq -c '[.error_count, .errors]' "$SUMMARY")" '[1,["could not pull openstates/scrapers:latest: error from registry: denied"]]'
expect "not called a block by the state's site" "$(jq -r .is_active_block "$SUMMARY")" false
expect "job, with the nightly release's older data" "$(job_result no-image)" red
expect "red because of the last step" "$(grep -c '^::error::ma was not scraped.*denied' "$TMP/no-image/no_image.log")" 1
expect "that step's condition" "$NO_IMAGE_IF" "\${{ !cancelled() && env.SCRAPE_FAILURE_TYPE == 'I1_NO_IMAGE' }}"
expect "the day is in the pushed warning_history.json" "$(pushed_type no-image)" "I1_NO_IMAGE"

echo "the waits can be set, and docker's reason is kept whatever it says"
export SCRAPE_PULL_WAITS="7 8"
export FAKE_PULL_ERROR='toomanyrequests: retry-after: 170.4ms, allowed: 44000/minute'
run_case too-many ma 194th ""
expect "waits" "$(waits too-many)" "7 8 "
expect "a reason with \"retry\" in it" "$(summary)" "could not pull openstates/scrapers:latest: $FAKE_PULL_ERROR"
SHA="sha256:$(printf '8d2feb%.0s' 1 2 3 4 5 6 7 8 9 10)8d2f"
IMAGE="ghcr.io/govbot-openstates-scrapers/openstates-scrapers"
for verb in Get Head; do
  export FAKE_PULL_ERROR="$verb \"https://ghcr.io/v2/govbot-openstates-scrapers/openstates-scrapers/manifests/$SHA\": denied"
  run_case "url-$verb" ma 194th "" "$IMAGE@$SHA"
  expect "no $verb URL, no digest" "$(summary)" "could not pull $IMAGE: denied"
done
export FAKE_PULL_ERROR="failed to resolve reference \"$IMAGE@$SHA\": failed to authorize: failed to fetch anonymous token: unexpected status: 403 Forbidden"
run_case long ma 194th "" "$IMAGE@$SHA"
expect "a long reason keeps its end, the cause" "$(summary | grep -c "^could not pull $IMAGE: .*unexpected status: 403 Forbidden$")" 1
unset SCRAPE_PULL_WAITS

echo "one refused pull, then a scrape that fails: the scrape's own failure is reported"
export FAKE_PULL=once FAKE_PULL_ERROR="403 Forbidden" FAKE_BILLS=0 FAKE_RUN_EXIT=1 FAKE_RUN_ERROR="KeyError: 'J'"
run_case once ma 194th ""
expect "failure type, not a block by the state" "$(jq -r .failure_type "$SUMMARY")" "S4_SITE_STRUCTURE"
expect "summary" "$(summary)" "KeyError: 'J'"
unset FAKE_PULL_ERROR FAKE_BILLS FAKE_RUN_EXIT FAKE_RUN_ERROR
export FAKE_PULL=refused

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
expect "the day is in the pushed warning_history.json" "$(pushed_type scrape-failed)" "UNKNOWN"

# nc-2025, run 53142273486 (2027-01-01): three attempts, each a 14-line traceback ending in this.
NC_ERROR="Session(s) 2027-2028 Session were reported by NorthCarolina.get_session_list() but were not found in NorthCarolina.legislative_sessions or NorthCarolina.ignored_scraped_sessions."
NC_TRACEBACK="Traceback (most recent call last):
  File \"/opt/venv/bin/os-update\", line 10, in <module>
    sys.exit(main())
             ~~~~^^
  File \"/opt/venv/lib/python3.13/site-packages/openstates/cli/update.py\", line 652, in main
    report = do_update(args, other, juris)
  File \"/opt/venv/lib/python3.13/site-packages/openstates/cli/update.py\", line 424, in do_update
    active_sessions = check_session_list(juris)
  File \"/opt/venv/lib/python3.13/site-packages/openstates/cli/update.py\", line 349, in check_session_list
    raise CommandError(
    ...<5 lines>...
    )
openstates.exceptions.CommandError: $NC_ERROR"

echo "the site lists a session the scraper doesn't know (nc-2025, 2027-01-01)"
export FAKE_BILLS=0 FAKE_RUN_EXIT=1 FAKE_RUN_ERROR="$NC_TRACEBACK"
run_case nc-new-session nc 2025 ""
expect "failure type" "$(jq -r .failure_type "$SUMMARY")" "S7_SESSION_LISTED_UNKNOWN"
expect "summary names the session" "$(summary)" "the site lists 2027-2028 Session, which the scraper doesn't know yet"
expect "not called a block by the site" "$(jq -r .is_active_block "$SUMMARY")" false
expect "job, with the nightly release's older data (today's colour, unchanged)" "$(job_result nc-new-session)" green
expect "the day is in the pushed warning_history.json" "$(pushed_type nc-new-session)" "S7_SESSION_LISTED_UNKNOWN"
expect "a ::warning:: names it" "$(grep -c "^::warning::.*S7_SESSION_LISTED_UNKNOWN.*2027-2028 Session" "$TMP/nc-new-session/fail.log")" 1

echo "a deep traceback: error_summary is its exception line, not a frame line"
export FAKE_RUN_ERROR="${NC_TRACEBACK%openstates.exceptions.*}KeyError: 'sponsors'"
run_case deep-traceback nc 2025 ""
expect "failure type" "$(jq -r .failure_type "$SUMMARY")" "S4_SITE_STRUCTURE"
expect "summary" "$(summary)" "KeyError: 'sponsors'"
unset FAKE_BILLS FAKE_RUN_EXIT FAKE_RUN_ERROR

echo "unsafe values are refused before docker runs"
run_case bad-session tx '90R;rm -rf /' ""
expect "exit 1" "$RC" 1
expect "no docker run" "$ARGS" ""
run_case bad-scrapers tx 90R 'bills $(id)'
expect "exit 1" "$RC" 1
expect "no docker run" "$ARGS" ""

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
