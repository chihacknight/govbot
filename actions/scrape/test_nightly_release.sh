#!/usr/bin/env bash
# Offline test for action.yml's "Update nightly release (rolling)" step: its own script, run
# against a fake `gh` that keeps one release's assets in files. Run: bash actions/scrape/test_nightly_release.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT
fails=0

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

# The steps' scripts, exactly as action.yml has them.
step() {  # <name> -> its script
  awk -v name="    - name: $1" '
    $0 == name { on = 1; next }
    on && /^    - name:/ { exit }
    on && body { sub(/^        /, ""); print }
    on && /^      run: \|/ { body = 1 }' "$HERE/action.yml"
}
step "Update nightly release (rolling)" > "$TMP/step.sh"
step "Fail the job if the nightly release wasn't updated" > "$TMP/final.sh"
[ -s "$TMP/step.sh" ] && [ -s "$TMP/final.sh" ] || { echo "✗ a step is missing from action.yml"; exit 1; }
FINAL_IF="$(grep -A1 -F -- "- name: Fail the job if the nightly release wasn't updated" "$HERE/action.yml" | sed -n 's/^ *if: //p')"

# The fake gh. State in $FAKE: `exists` when the release exists; assets/<id>.name, .data and .state.
# FAIL_READ=1: reading the release answers HTTP 502. FAIL_READS_FROM=<n>: the nth read and every
# later one answer 502. FLAKY_READ=1: only the first read answers 502. BAD_JSON=1: reads answer 200
# with an error object, not a release. FAIL_UPLOAD=1: the upload fails. STARTER_ONCE=1: the first
# upload fails partway and leaves a starter asset. Like gh, an upload onto an existing name fails
# unless --clobber is given.
mkdir -p "$TMP/bin"
cat > "$TMP/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -uo pipefail
echo "gh $*" >> "$FAKE/calls"
release_json() {
  printf '{"tag_name":"nightly","assets":['
  local sep=""
  for f in "$FAKE"/assets/*.name; do
    [ -e "$f" ] || continue
    local st="uploaded"; [ -e "${f%.name}.state" ] && st="$(cat "${f%.name}.state")"
    printf '%s{"id":%s,"name":"%s","state":"%s"}' "$sep" "$(basename "$f" .name)" "$(cat "$f")" "$st"; sep=","
  done
  printf ']}'
}
next_id() { local n; n=$(( $(cat "$FAKE/next_id" 2>/dev/null || echo 100) + 1 )); echo "$n" > "$FAKE/next_id"; echo "$n"; }
add_asset() { local id; id="$(next_id)"; basename "$1" > "$FAKE/assets/$id.name"; cp "$1" "$FAKE/assets/$id.data"; }
case "$1 $2" in
  "api repos/"*"/releases/tags/nightly")
    n=$(( $(cat "$FAKE/reads" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$FAKE/reads"
    if [ -n "${FAIL_READ:-}" ] || { [ -n "${FAIL_READS_FROM:-}" ] && [ "$n" -ge "$FAIL_READS_FROM" ]; } \
      || { [ -n "${FLAKY_READ:-}" ] && [ "$n" -eq 1 ]; }; then
      echo '{"message":"Bad Gateway"}'; echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1
    fi
    [ -z "${BAD_JSON:-}" ] || { echo '{"message":"Server Error"}'; exit 0; }
    [ -e "$FAKE/exists" ] || { echo '{"message":"Not Found","status":"404"}'; echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    if [ "${3:-}" = "--jq" ]; then release_json | jq -r "$4"; else release_json; fi ;;
  "api -X")
    id="${4##*/}"
    [ -e "$FAKE/assets/$id.name" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    case "$3" in
      DELETE) rm "$FAKE/assets/$id.name" "$FAKE/assets/$id.data" ;;
      PATCH) echo "${6#name=}" > "$FAKE/assets/$id.name"; echo '{}' ;;
    esac ;;
  "release create")
    [ ! -e "$FAKE/exists" ] || { echo "a release with the same tag name already exists: nightly" >&2; exit 1; }
    touch "$FAKE/exists"; add_asset "${@: -1}" ;;
  "release upload")
    [ -z "${FAIL_UPLOAD:-}" ] || { echo "upload failed: HTTP 500" >&2; exit 1; }
    f="${@: -1}"; an="$(basename "$f")"
    for e in "$FAKE"/assets/*.name; do
      [ -e "$e" ] && [ "$(cat "$e")" = "$an" ] || continue
      case " $* " in
        *" --clobber "*) rm -f "$e" "${e%.name}.data" "${e%.name}.state" ;;
        *) echo "asset under the same name already exists: $an" >&2; exit 1 ;;
      esac
    done
    add_asset "$f"
    if [ -n "${STARTER_ONCE:-}" ] && [ ! -e "$FAKE/starter_done" ]; then
      touch "$FAKE/starter_done"; echo starter > "$FAKE/assets/$(cat "$FAKE/next_id").state"
      echo "upload failed partway: HTTP 502" >&2; exit 1
    fi ;;
  "release delete")
    rm -rf "$FAKE/exists" "$FAKE/assets"; mkdir -p "$FAKE/assets" ;;
  *) echo "fake gh: unexpected: $*" >&2; exit 2 ;;
esac
EOF
chmod +x "$TMP/bin/gh"

run_case() {  # <case> [existing asset names, or "-"...] -> exit code in $CODE, log in $LOG; state in $TMP/<case>/fake
  local d="$TMP/$1"; shift
  export FAKE="$d/fake"; mkdir -p "$FAKE/assets" "$d/ws" "$d/runner"
  for a in "$@"; do  # "-": the release exists with no asset
    touch "$FAKE/exists"; [ "$a" = - ] && continue
    local an="${a%%:*}" ast=""; [ "$an" = "$a" ] || ast="${a#*:}"
    echo "old $an" > "$d/$an"; (FAIL_UPLOAD= FAIL_READ= STARTER_ONCE= PATH="$TMP/bin:$PATH" gh release upload nightly "$d/$an" >/dev/null)
    [ -z "$ast" ] || echo "$ast" > "$FAKE/assets/$(cat "$FAKE/next_id").state"
  done
  rm -f "$FAKE/reads"
  : > "$FAKE/calls"
  echo "new scrape" > "$d/ws/scrape-snapshot-nightly.tgz"
  LOG="$d/log"; ENVF="$d/github_env"; : > "$ENVF"
  (PATH="$TMP/bin:$PATH" GH_REPO=org/xx-1-scraper TGZ="$d/ws/scrape-snapshot-nightly.tgz" RUNNER_TEMP="$d/runner" \
    GITHUB_ENV="$ENVF" RETRY_WAIT=0 bash -eo pipefail "$TMP/step.sh") > "$LOG" 2>&1
  CODE=$?
}
names() { cat "$FAKE"/assets/*.name 2>/dev/null | sort | tr '\n' ' ' | sed 's/ $//'; }
data_of() { for f in "$FAKE"/assets/*.name; do [ "$(cat "$f")" = "$1" ] && cat "${f%.name}.data"; done; }
marked() { grep -c '^NIGHTLY_RELEASE_FAILED=1$' "$ENVF"; }
deletes() { grep -c "^gh api -X DELETE" "$FAKE/calls"; }
deleted_release() { grep -c "^gh release delete" "$FAKE/calls"; }

echo "No nightly release yet (a new pair's first run)"
run_case first
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "release holds the new tarball" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "Nightly release with yesterday's tarball"
run_case daily scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "one asset, no incoming- left" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"
expect "the release itself is never deleted" "$(deleted_release)" 0

echo "A run that stopped mid-swap left incoming-scrape-snapshot-nightly.tgz"
run_case leftover scrape-snapshot-nightly.tgz incoming-scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "one asset, the leftover gone" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "The release exists but has no asset"
run_case empty -
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "release holds the new tarball" "$(names)" "scrape-snapshot-nightly.tgz"

echo "Reading the release fails (not a 404)"
FAIL_READ=1 run_case readfail scrape-snapshot-nightly.tgz
expect "the step exits 0, so the commit still runs" "$CODE" 0
expect "the failure mark is set" "$(marked)" 1
expect "the error is shown" "$(grep -m1 -c "::error::Couldn't read the nightly release: .*HTTP 502" "$LOG")" 1
expect "no create after it" "$(grep -c '^gh release create' "$FAKE/calls")" 0
expect "yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"

echo "The upload fails"
FAIL_UPLOAD=1 run_case uploadfail scrape-snapshot-nightly.tgz
expect "the step exits 0, so the commit still runs" "$CODE" 0
expect "the failure mark is set" "$(marked)" 1
expect "the error is shown" "$(grep -m1 -c 'upload failed: HTTP 500' "$LOG")" 1
expect "yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"

echo "A run that stopped after deleting the old asset: only incoming- is left, and this upload fails"
FAIL_UPLOAD=1 run_case lone_leftover_fail incoming-scrape-snapshot-nightly.tgz
expect "the step exits 0, so the commit still runs" "$CODE" 0
expect "the failure mark is set" "$(marked)" 1
expect "the leftover is renamed into place, not deleted" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with the leftover's data" "$(data_of scrape-snapshot-nightly.tgz)" "old incoming-scrape-snapshot-nightly.tgz"

echo "Only incoming- is left, and this upload works"
run_case lone_leftover incoming-scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "one asset" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "A read fails partway (at each read in turn): nothing is deleted or renamed"
for n in 2 3 4 5 6; do
  FAIL_READS_FROM=$n run_case "readfail$n" scrape-snapshot-nightly.tgz incoming-scrape-snapshot-nightly.tgz
  expect "read $n fails: the commit still runs" "$CODE" 0
  expect "read $n fails: the failure mark is set" "$(marked)" 1
  # reads 2-4 come before any change; by read 5 the stale leftover beside the asset is gone (right)
  if [ "$n" -le 4 ]; then expect "read $n fails: nothing deleted" "$(deletes)" 0
  else expect "read $n fails: only the stale leftover deleted" "$(deletes)" 1; fi
  expect "read $n fails: yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"
done

echo "Only a half-uploaded (starter) incoming- is left"
run_case starter incoming-scrape-snapshot-nightly.tgz:starter
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "the starter isn't renamed into place: one asset" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "The first upload fails partway and leaves a starter; the retry replaces it (--clobber)"
STARTER_ONCE=1 run_case starter_retry scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "the failed try is in the log" "$(grep -c 'try 1 of 3' "$LOG")" 1
expect "one asset, no starter left" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "The release answers with something that isn't a list of assets"
BAD_JSON=1 run_case badjson scrape-snapshot-nightly.tgz
expect "the commit still runs" "$CODE" 0
expect "the failure mark is set" "$(marked)" 1
expect "the error is shown" "$(grep -c "isn't a list of assets" "$LOG")" 1
expect "nothing deleted" "$(deletes)" 0
expect "yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"

echo "The first read fails once, then works (retry)"
FLAKY_READ=1 run_case flaky scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "no failure mark" "$(marked)" 0
expect "the failed try is in the log" "$(grep -c 'try 1 of 3' "$LOG")" 1
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "The last step, after a failed release update"
expect "it runs only when the mark is set (and every step before it passed)" "$FINAL_IF" "env.NIGHTLY_RELEASE_FAILED == '1'"
for commit in true false; do
  sed "s/\${{ inputs.commit-and-push }}/$commit/" "$TMP/final.sh" > "$TMP/final-$commit.sh"
  out="$(bash -eo pipefail "$TMP/final-$commit.sh" 2>&1)"; code=$?
  expect "commit-and-push $commit: it fails the job" "$code" 1
done
expect "its error says the data was committed" "$(bash "$TMP/final-true.sh" 2>&1 | grep -c '^::error::The scraped data was committed, but the nightly release')" 1
expect "and no such claim without a commit" "$(bash "$TMP/final-false.sh" 2>&1 | grep -c 'committed')" 0
expect "the release step shows the error" "$(grep -c "^::error::The nightly release wasn't updated (exit 1" "$TMP/uploadfail/log")" 1

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "$fails failed"; exit 1; fi
