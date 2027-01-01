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

# The step's script, exactly as action.yml has it.
awk -v name="    - name: Update nightly release (rolling)" '
  $0 == name { on = 1; next }
  on && /^    - name:/ { exit }
  on && body { sub(/^        /, ""); print }
  on && /^      run: \|/ { body = 1 }' "$HERE/action.yml" > "$TMP/step.sh"
[ -s "$TMP/step.sh" ] || { echo "✗ step not found in action.yml"; exit 1; }

# The fake gh. State in $FAKE: `exists` when the release exists; assets/<id>.name and <id>.data.
# FAIL_READ=1: reading the release answers HTTP 502. FAIL_UPLOAD=1: the upload fails.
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
    printf '%s{"id":%s,"name":"%s"}' "$sep" "$(basename "$f" .name)" "$(cat "$f")"; sep=","
  done
  printf ']}'
}
next_id() { local n; n=$(( $(cat "$FAKE/next_id" 2>/dev/null || echo 100) + 1 )); echo "$n" > "$FAKE/next_id"; echo "$n"; }
add_asset() { local id; id="$(next_id)"; basename "$1" > "$FAKE/assets/$id.name"; cp "$1" "$FAKE/assets/$id.data"; }
case "$1 $2" in
  "api repos/"*"/releases/tags/nightly")
    [ -z "${FAIL_READ:-}" ] || { echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; }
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
    add_asset "${@: -1}" ;;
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
    echo "old $a" > "$d/$a"; (FAIL_UPLOAD= FAIL_READ= PATH="$TMP/bin:$PATH" gh release upload nightly "$d/$a" >/dev/null)
  done
  : > "$FAKE/calls"
  echo "new scrape" > "$d/ws/scrape-snapshot-nightly.tgz"
  LOG="$d/log"
  (PATH="$TMP/bin:$PATH" GH_REPO=org/xx-1-scraper TGZ="$d/ws/scrape-snapshot-nightly.tgz" RUNNER_TEMP="$d/runner" \
    bash "$TMP/step.sh") > "$LOG" 2>&1
  CODE=$?
}
names() { cat "$FAKE"/assets/*.name 2>/dev/null | sort | tr '\n' ' ' | sed 's/ $//'; }
data_of() { for f in "$FAKE"/assets/*.name; do [ "$(cat "$f")" = "$1" ] && cat "${f%.name}.data"; done; }
deleted_release() { grep -c "^gh release delete" "$FAKE/calls"; }

echo "No nightly release yet (a new pair's first run)"
run_case first
expect "step succeeds" "$CODE" 0
expect "release holds the new tarball" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "Nightly release with yesterday's tarball"
run_case daily scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "one asset, no incoming- left" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"
expect "the release itself is never deleted" "$(deleted_release)" 0

echo "A run that stopped mid-swap left incoming-scrape-snapshot-nightly.tgz"
run_case leftover scrape-snapshot-nightly.tgz incoming-scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "one asset, the leftover gone" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

echo "The release exists but has no asset"
run_case empty -
expect "step succeeds" "$CODE" 0
expect "release holds the new tarball" "$(names)" "scrape-snapshot-nightly.tgz"

echo "Reading the release fails (not a 404)"
FAIL_READ=1 run_case readfail scrape-snapshot-nightly.tgz
expect "step fails" "$CODE" 1
expect "the error is shown" "$(grep -c "::error::Couldn't read the nightly release: gh: Bad Gateway (HTTP 502)" "$LOG")" 1
expect "no create after it" "$(grep -c '^gh release create' "$FAKE/calls")" 0
expect "yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"

echo "The upload fails"
FAIL_UPLOAD=1 run_case uploadfail scrape-snapshot-nightly.tgz
expect "step fails" "$CODE" 1
expect "the error is shown" "$(grep -c 'upload failed: HTTP 500' "$LOG")" 1
expect "yesterday's tarball stays" "$(data_of scrape-snapshot-nightly.tgz)" "old scrape-snapshot-nightly.tgz"

echo "A run that stopped after deleting the old asset: only incoming- is left, and this upload fails"
FAIL_UPLOAD=1 run_case lone_leftover_fail incoming-scrape-snapshot-nightly.tgz
expect "step fails" "$CODE" 1
expect "the leftover is renamed into place, not deleted" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with the leftover's data" "$(data_of scrape-snapshot-nightly.tgz)" "old incoming-scrape-snapshot-nightly.tgz"

echo "Only incoming- is left, and this upload works"
run_case lone_leftover incoming-scrape-snapshot-nightly.tgz
expect "step succeeds" "$CODE" 0
expect "one asset" "$(names)" "scrape-snapshot-nightly.tgz"
expect "with this run's data" "$(data_of scrape-snapshot-nightly.tgz)" "new scrape"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "$fails failed"; exit 1; fi
