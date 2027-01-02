#!/usr/bin/env bash
# Offline test for scrape-ca.sh: a failed or empty CA scrape must copy nothing, make no
# tarball, and set SCRAPE_FAILURE_TYPE. A fake `docker` on PATH stands in for MariaDB, the
# download step and os-update, so nothing touches the network.
# Needs bash, jq, rsync, tar. Run: bash actions/scrape/test_scrape_ca.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT; echo "tmp: $TMP"
fails=0

mkdir -p "$TMP/bin"
# scrape-ca.sh waits 15 s for MariaDB; nothing to wait for here.
printf '#!/usr/bin/env bash\nexit 0\n' > "$TMP/bin/sleep"
cat > "$TMP/bin/docker" <<'FAKE'
#!/usr/bin/env bash
# fake docker. FAKE_CA_MODE says what os-update does:
#   ok        saves 3 bills plus the jurisdiction file, exit 0
#   noobjects saves the jurisdiction and 3 organization files, "no objects returned", exit 1
#   crash     saves nothing, some other error, exit 1
#   empty     saves the jurisdiction file only, exit 0
#   newsession the site lists a session the scraper doesn't know (os-update's CommandError), exit 1
case "$1" in
  pull|stop|rm) exit 0 ;;
esac
shift  # run
host_data=""; detached=no; cmd=""
while [ $# -gt 0 ]; do
  case "$1" in
    -d) detached=yes; shift ;;
    -v) [ -z "$host_data" ] && host_data="${2%%:*}"; shift 2 ;;
    -c) cmd="$2"; shift 2 ;;
    *) shift ;;
  esac
done
[ "$detached" = yes ] && { echo "fake-mysql-id"; exit 0; }
case "$cmd" in
  *os-update*) ;;
  *scrapers.ca.download*) echo "${cmd##*&& }" >> "$FAKE_DOCKER_LOG.download"; echo "loaded pubinfo_daily_Fri.zip"; exit 0 ;;
  *) echo "fake docker: unexpected command: $cmd" >&2; exit 99 ;;
esac
echo "${cmd##*&& }" >> "$FAKE_DOCKER_LOG"
mkdir -p "$host_data/ca"
case "$FAKE_CA_MODE" in
  ok)
    echo '{}' > "$host_data/ca/jurisdiction_ca.json"
    for i in 1 2 3; do echo "{\"identifier\": \"AB $i\"}" > "$host_data/ca/bill_$i.json"; done
    printf 'ca (scrape)\nbills scrape:\n  objects:\n    bill: 3\n'
    exit 0 ;;
  noobjects)
    echo '{}' > "$host_data/ca/jurisdiction_ca.json"
    for i in 1 2 3; do echo '{}' > "$host_data/ca/organization_$i.json"; done
    echo "openstates.exceptions.ScrapeError: no objects returned from CABillScraper scrape"
    exit 1 ;;
  crash)
    echo "sqlalchemy.exc.OperationalError: (2003, \"Can't connect to MySQL server\")"
    exit 1 ;;
  empty)
    echo '{}' > "$host_data/ca/jurisdiction_ca.json"
    exit 0 ;;
  newsession)
    echo "Traceback (most recent call last):"
    echo '  File "/opt/venv/lib/python3.13/site-packages/openstates/cli/update.py", line 349, in check_session_list'
    echo "    raise CommandError("
    echo "openstates.exceptions.CommandError: Session(s) 20292030 were reported by California.get_session_list() but were not found in California.legislative_sessions or California.ignored_scraped_sessions."
    exit 1 ;;
esac
FAKE
chmod +x "$TMP/bin/sleep" "$TMP/bin/docker"
# macOS's bsdtar has no --mode (GNU tar on the runners does): drop it so the test runs locally too.
if ! tar --mode=755 -cf /dev/null -C "$TMP" bin >/dev/null 2>&1; then
  REAL_TAR="$(command -v tar)"
  printf '#!/usr/bin/env bash\na=()\nfor x in "$@"; do [[ "$x" == --mode=* ]] || a+=("$x"); done\nexec %q "${a[@]}"\n' \
    "$REAL_TAR" > "$TMP/bin/tar"
  chmod +x "$TMP/bin/tar"
fi

run_case() {  # <name> <mode> <session> -> sets RC, ARGS, OUT
  local d="$TMP/$1"; mkdir -p "$d/work" "$d/out/_data/ca"
  OUT="$d/out"
  # What the scraper repo already holds: must survive a failed run.
  echo '{"identifier": "AB 999"}' > "$OUT/_data/ca/bill_old.json"
  export FAKE_DOCKER_LOG="$d/docker.log"; : > "$FAKE_DOCKER_LOG"
  : > "$d/github_env"; rm -f "$FAKE_DOCKER_LOG.download"
  PATH="$TMP/bin:$PATH" FAKE_CA_MODE="$2" GITHUB_ENV="$d/github_env" \
    bash "$HERE/scrape-ca.sh" "$d/work" "$OUT" latest "$3" > "$d/stdout.log" 2>&1
  RC=$?
  ARGS="$(cat "$FAKE_DOCKER_LOG")"
  DOWNLOAD="$(cat "$FAKE_DOCKER_LOG.download" 2>/dev/null)"
  ENV_TYPE="$(sed -n 's/^SCRAPE_FAILURE_TYPE=//p' "$d/github_env")"
  ENV_EXIT="$(sed -n 's/^SCRAPE_EXIT_CODE=//p' "$d/github_env")"
  ENV_REPLACED="$(sed -n 's/^SCRAPE_REPLACED_DATA=//p' "$d/github_env")"
  JSON_TYPE="$(jq -r '.failure_type' "$OUT/scrape-summary.json" 2>/dev/null || echo "no summary")"
  HISTORY_TYPE="$(jq -r '.[].failure_type' "$OUT/.windycivi/warning_history.json" 2>/dev/null || echo "no history")"
}

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}
tarball() { [ -f "$OUT/scrape-snapshot-nightly.tgz" ] && echo present || echo absent; }
old_bill() { [ -f "$OUT/_data/ca/bill_old.json" ] && echo kept || echo removed; }
bills_out() { find "$OUT/_data/ca" -name 'bill_*.json' | wc -l | tr -d ' '; }
# action.yml's commit step on $OUT, as the job runs it: a checkout with an origin, the case's
# GITHUB_ENV loaded. -> "<subject>|<Scrape-Complete trailer>" of origin's tip.
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
awk -v name="    - name: Commit and push scraped files" '
  $0 == name { on = 1; next }
  on && /^    - name:/ { exit }
  on && body { sub(/^        /, ""); print }
  on && /^      run: \|/ { body = 1 }' "$HERE/action.yml" |
  sed -e 's/\${{ inputs.state }}/ca/g' -e 's/\${{ inputs.branch }}/main/g' \
      -e 's/\${{ inputs.force-update }}/false/g' -e "s#\${{ github.action_path }}#$HERE#g" > "$TMP/commit.sh"
commit_tip() {
  local d; d="$(dirname "$OUT")"
  git init -q --bare -b main "$d/origin.git"
  git -C "$OUT" init -q -b main && git -C "$OUT" remote add origin "$d/origin.git"
  git -C "$OUT" commit -q --allow-empty -m start && git -C "$OUT" push -q origin main 2>/dev/null
  grep -E '^[A-Z_]+=' "$d/github_env" > "$d/env.sh"
  ( cd "$OUT" && set -a && . "$d/env.sh"; set +a
    GITHUB_WORKSPACE="$OUT" GITHUB_STEP_SUMMARY="$d/step_summary" bash "$TMP/commit.sh" ) > "$d/commit.log" 2>&1
  git -C "$d/origin.git" log -1 --format='%s|%(trailers:key=Scrape-Complete,valueonly)' main | sed 's/ - 20[0-9-]* [0-9:]* UTC|/|/' | tr -d '\n'
}

echo "1. a good scrape of a named session (CA 20272028)"
run_case ok ok 20272028
expect "exit code" "$RC" 0
expect "download loads that year's full dump" "$DOWNLOAD" "/opt/venv/bin/python -m scrapers.ca.download --year 2027"
expect "os-update gets the session" "$ARGS" "/opt/venv/bin/os-update ca bills session=20272028 --scrape --fastmode"
expect "tarball" "$(tarball)" present
expect "_data/ca synced (--delete drops the old bill)" "$(old_bill) $(bills_out)" "removed 3"
expect "SCRAPE_FAILURE_TYPE" "$ENV_TYPE" NONE
expect "SCRAPE_EXIT_CODE" "$ENV_EXIT" 0
expect "summary failure_type" "$JSON_TYPE" NONE
expect "warning history (the daily digest reads it)" "$HISTORY_TYPE" NONE
expect "SCRAPE_REPLACED_DATA (the folder is this scrape)" "$ENV_REPLACED" true
expect "the commit: Scrape-Complete: yes" "$(commit_tip)" "🕷️ Scrape data for ca|yes"

echo "2. no objects returned for a named session (CA 20252026 since 12-08)"
run_case named noobjects 20252026
expect "exit code" "$RC" 1
expect "download loads the full 2025 dump, not just the daily file" "$DOWNLOAD" "/opt/venv/bin/python -m scrapers.ca.download --year 2025"
expect "tarball" "$(tarball)" absent
expect "_data/ca untouched" "$(old_bill) $(bills_out)" "kept 1"
expect "SCRAPE_FAILURE_TYPE (warned, not benign)" "$ENV_TYPE" S3_SESSION_CONFIG
expect "SCRAPE_EXIT_CODE" "$ENV_EXIT" 1
expect "summary failure_type" "$JSON_TYPE" S3_SESSION_CONFIG
expect "warning history" "$HISTORY_TYPE" S3_SESSION_CONFIG
expect "no SCRAPE_REPLACED_DATA" "$ENV_REPLACED" ""
expect "the commit: Scrape-Complete: no" "$(commit_tip)" "🕷️ Scrape data for ca|no"

echo "3. no objects returned with no session named (OpenStates' active sessions)"
run_case unnamed noobjects ""
expect "exit code" "$RC" 1
expect "no session: the newest daily file only" "$DOWNLOAD" "/opt/venv/bin/python -m scrapers.ca.download"
expect "os-update gets no session" "$ARGS" "/opt/venv/bin/os-update ca bills --scrape --fastmode"
expect "tarball" "$(tarball)" absent
expect "_data/ca untouched" "$(old_bill) $(bills_out)" "kept 1"
expect "SCRAPE_FAILURE_TYPE" "$ENV_TYPE" S1_OUT_OF_SESSION

echo "4. some other failure, nothing saved"
run_case crash crash 20272028
expect "exit code" "$RC" 1
expect "tarball" "$(tarball)" absent
expect "_data/ca untouched" "$(old_bill) $(bills_out)" "kept 1"
expect "SCRAPE_FAILURE_TYPE" "$ENV_TYPE" UNKNOWN

echo "5. exit 0 but no bills saved"
run_case empty empty 20272028
expect "exit code" "$RC" 0
expect "tarball" "$(tarball)" absent
expect "_data/ca untouched" "$(old_bill) $(bills_out)" "kept 1"
expect "SCRAPE_FAILURE_TYPE" "$ENV_TYPE" UNKNOWN

echo "6. the site lists a session the scraper doesn't know (as NC on 2027-01-01)"
run_case newsession newsession 20252026
expect "exit code" "$RC" 1
expect "tarball" "$(tarball)" absent
expect "_data/ca untouched" "$(old_bill) $(bills_out)" "kept 1"
expect "SCRAPE_FAILURE_TYPE" "$ENV_TYPE" S7_SESSION_LISTED_UNKNOWN
expect "warning history" "$HISTORY_TYPE" S7_SESSION_LISTED_UNKNOWN
expect "error_summary names the session" "$(jq -r '.[].error_summary' "$OUT/.windycivi/warning_history.json")" \
  "the site lists 20292030, which the scraper doesn't know yet"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
