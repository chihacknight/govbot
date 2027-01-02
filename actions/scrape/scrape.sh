#!/usr/bin/env bash
set -euo pipefail

# Resolved before any `cd` below changes the working directory -- used to find
# fold_scrape_log.awk regardless of the caller's cwd.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Usage: scrape.sh <state> [DOCKER_IMAGE] [working_dir] [output_dir] [api_keys_json] [branch]
#   state: State abbreviation (e.g., "id", "il", "tx", "ny", or "usa")
#   DOCKER_IMAGE: Full Docker image reference (defaults to "openstates/scrapers:latest")
#   working_dir: Optional working directory (defaults to current directory)
#   output_dir: Optional output directory for tarball (defaults to current directory)
#   api_keys_json: Optional JSON object with API keys (defaults to "{}")
#   branch: Git branch the incremental auto-save should push to (defaults to "main",
#           should match whatever branch the caller's later "Commit and push" step uses)
#   session: Optional OpenStates session id (e.g. "90R", "2025_26"). Empty = whatever
#            OpenStates' code marks "active" (the old behaviour, which silently drops a
#            session once OpenStates stops marking it active). A per-session repo always
#            sets this.
#   scrapers: Optional space-separated scraper names (e.g. "bills votes"). Empty = "bills".
#             Nine states keep roll calls in a separate `votes` scraper (CT IA KS MA MD NM
#             OR PR TX); without it their scrapes have no votes.

STATE="${1:-}"
DOCKER_IMAGE="${2:-openstates/scrapers:latest}"
WORKING_DIR="${3:-$(pwd)}"
OUTPUT_DIR="${4:-$(pwd)}"
API_KEYS_JSON="${5:-{}}"
BRANCH="${6:-main}"
SESSION="${7:-}"
SCRAPERS="${8:-}"

if [ -z "$STATE" ]; then
  echo "Error: State argument is required" >&2
  exit 1
fi

# Both reach the docker command line, so allow only what real ids and scraper names use.
if ! [[ "$SESSION" =~ ^[A-Za-z0-9._-]*$ ]]; then
  echo "Error: session '${SESSION}' may only contain letters, digits, '.', '_' and '-'" >&2
  exit 1
fi
if ! [[ "$SCRAPERS" =~ ^[a-z_\ ]*$ ]]; then
  echo "Error: scrapers '${SCRAPERS}' must be space-separated lowercase scraper names" >&2
  exit 1
fi

# os-update reads "(scraper (key=value)*)+": a key=value belongs to the scraper named
# just before it (openstates-core cli/update.py, do_update). So with a session, every
# scraper gets its own session=: "bills session=90R votes session=90R". Note os-update
# still requires the state to have SOME active session (check_session_list), even when
# session= names an inactive one.
SCRAPER_ARGS=()
for scraper in ${SCRAPERS:-bills}; do
  SCRAPER_ARGS+=("$scraper")
  [ -n "$SESSION" ] && SCRAPER_ARGS+=("session=${SESSION}")
done
if [ -n "$SESSION" ]; then
  echo "🗂️ Scraping session ${SESSION}: ${SCRAPER_ARGS[*]}"
else
  echo "🗂️ No session given, OpenStates' active sessions: ${SCRAPER_ARGS[*]}"
fi

cd "$WORKING_DIR"
mkdir -p _working/_data _working/_cache

# Log file to capture Docker output for summary
SCRAPE_LOG="${OUTPUT_DIR}/scrape-output.log"
> "$SCRAPE_LOG"  # Clear/create log file

# Folds consecutive INFO-level lines into collapsible GitHub Actions log groups
# in the terminal/step output -- $SCRAPE_LOG itself stays raw and ungrouped
# (docker's output is teed to it *before* this filter below), since scrape.sh's
# own parsing further down greps that file and shouldn't have to account for
# ::group::/::endgroup:: markers. See fold_scrape_log.awk for the folding rule.
# Run with LC_ALL=C: under a UTF-8 locale macOS awk stops ("multibyte conversion failure")
# on the first byte that isn't UTF-8, which failed the attempt and cut the log short.
FOLD_LOG="${SCRIPT_DIR}/fold_scrape_log.awk"

# Hides the runner's IP address: the scraper image prints it at the start of every run
# (two "external IP" lines), and on a proxy run urllib3 names the proxy's address on every
# request; the step log is public. Runs first in the pipe, so neither the step log nor
# $SCRAPE_LOG ever holds it. LC_ALL=C: BSD sed stops on a non-UTF-8 byte otherwise. Under
# pipefail the pipe still fails when docker does (sed itself exits 0). See mask_ip.sed.
MASK_IP="${SCRIPT_DIR}/mask_ip.sed"

# --- Incremental auto-commit, mirroring actions/extract's 30-minute auto-save ---
#
# The scraper writes into $WORKING_DIR/_working/_data/${STATE}, a Docker-mounted
# temp directory outside the git checkout -- nothing lands in $OUTPUT_DIR (the
# git repo) or gets committed until the whole scrape finishes and the wipe/copy
# block below runs. For a state that can take many hours (e.g. FL), that means
# a runner crash or lost-connection mid-scrape loses everything, not just the
# most recent bit of progress -- discovered the hard way after a 21-hour FL
# run died to "runner lost communication" with nothing to show for it.
#
# This loop periodically copies whatever's landed so far into $OUTPUT_DIR and
# commits it, same spirit as extract's background loop. Unlike the final
# wipe-then-replace block below, this is additive only (rsync without
# --delete) -- the scrape is still in progress, so the full/correct file set
# doesn't exist yet, and deleting anything here could discard real data still
# mid-write. The final block still does the authoritative wipe + rebuild once
# the scrape actually completes, which naturally cleans up anything stale left
# behind by these incremental saves (e.g. a bill whose UUID changed between an
# auto-save and the final commit).
AUTOSAVE_INTERVAL="${SCRAPE_AUTOSAVE_INTERVAL:-1800}"  # 30 minutes, overridable for tests
AUTOSAVE_FLAG="$(mktemp -d)/scrape_running_${STATE}"
touch "$AUTOSAVE_FLAG"

(
  while [ -f "$AUTOSAVE_FLAG" ]; do
    sleep "$AUTOSAVE_INTERVAL"
    [ -f "$AUTOSAVE_FLAG" ] || break

    SRC_DIR="${WORKING_DIR}/_working/_data/${STATE}"
    [ -d "$SRC_DIR" ] || continue
    SRC_COUNT=$(find "$SRC_DIR" -type f -name '*.json' 2>/dev/null | wc -l | tr -d ' ')
    [ "$SRC_COUNT" -gt 0 ] || continue

    echo "⏰ [$(date -u +%Y-%m-%dT%H:%M:%SZ)] Auto-saving ${SRC_COUNT} in-progress ${STATE} files..."

    mkdir -p "${OUTPUT_DIR}/_data/${STATE}"
    if command -v rsync >/dev/null 2>&1; then
      rsync -a "$SRC_DIR/" "${OUTPUT_DIR}/_data/${STATE}/"
    else
      cp -rn "$SRC_DIR"/* "${OUTPUT_DIR}/_data/${STATE}/" 2>/dev/null || true
    fi

    (
      cd "$OUTPUT_DIR"
      git config --local user.email "action@github.com" 2>/dev/null || true
      git config --local user.name "GitHub Action" 2>/dev/null || true
      git add "_data/${STATE}/" 2>/dev/null || true
      if ! git diff --staged --quiet; then
        # Its body says it isn't a complete scrape (format reads the trailer; the subject stays).
        git commit -m "🔄 Auto-save in-progress scrape for ${STATE} - $(date -u +%Y-%m-%dT%H:%M:%SZ)" \
          -m "Scrape-Complete: no" || true
        for i in 1 2 3; do
          # Conflicts in _data resolve to this run's files; never commits conflict markers.
          if SCRAPE_COMPLETE=no bash "${SCRIPT_DIR}/merge_keep_scrape.sh" "${STATE}" "${BRANCH}" 2>&1 && \
             git push origin "${BRANCH}" 2>&1; then
            echo "✅ Auto-saved progress (attempt $i)"
            break
          fi
          echo "⚠️ Auto-save push failed (attempt $i), retrying..."
          sleep 5
        done
      fi
    )
  done
) &
AUTOSAVE_PID=$!
echo "🔄 Incremental auto-save started (PID: $AUTOSAVE_PID, every ${AUTOSAVE_INTERVAL}s)"

# Parse API keys from JSON and build Docker env flags
# Use array to properly handle values with spaces/special chars
DOCKER_ENV_FLAGS=()
if [ -n "$API_KEYS_JSON" ] && [ "$API_KEYS_JSON" != "{}" ]; then
  echo "🔑 Parsing API keys..."
  # Extract all keys from JSON and build -e flags for Docker
  # List of known API key environment variables
  API_KEY_NAMES=(
    "DC_API_KEY"
    "NEW_YORK_API_KEY"
    "INDIANA_API_KEY"
    "USER_AGENT"
    "HTTPS_PROXY"
    "HTTP_PROXY"
  )

  for key_name in "${API_KEY_NAMES[@]}"; do
    # Try to extract key value from JSON using jq (if available) or fallback to grep
    if command -v jq >/dev/null 2>&1; then
      key_value=$(echo "$API_KEYS_JSON" | jq -r ".${key_name} // empty" 2>/dev/null || echo "")
    else
      # Fallback: use grep/sed to extract (basic parsing)
      key_value=$(echo "$API_KEYS_JSON" | grep -o "\"${key_name}\"[[:space:]]*:[[:space:]]*\"[^\"]*\"" | sed 's/.*"\([^"]*\)"$/\1/' || echo "")
    fi

    if [ -n "$key_value" ] && [ "$key_value" != "null" ]; then
      # Add to array with proper quoting for values with spaces
      DOCKER_ENV_FLAGS+=(-e "${key_name}=${key_value}")
      # GitHub hides a secret only as the whole string: hide the proxy URL, its host and its
      # password on their own too, in case any turns up in the scraper's output. Only on a
      # GitHub runner, which reads these lines and never shows them: run by hand, they would
      # print the proxy value in the clear.
      if { [ "$key_name" = "HTTPS_PROXY" ] || [ "$key_name" = "HTTP_PROXY" ]; } && \
          [ "${GITHUB_ACTIONS:-}" = "true" ]; then
        echo "::add-mask::${key_value}"
        proxy_host="${key_value#*://}"     # scheme
        proxy_host="${proxy_host%%/*}"     # path
        proxy_pass=""
        if [[ "$proxy_host" == *@* ]]; then
          proxy_user_info="${proxy_host%@*}"
          if [[ "$proxy_user_info" == *:* ]]; then proxy_pass="${proxy_user_info#*:}"; fi
        fi
        proxy_host="${proxy_host##*@}"     # user:password@
        if [[ "$proxy_host" == \[* ]]; then
          proxy_host="${proxy_host#\[}"; proxy_host="${proxy_host%%]*}"  # [IPv6]:port
        else
          proxy_host="${proxy_host%%:*}"   # :port
        fi
        if [ -n "$proxy_host" ]; then echo "::add-mask::${proxy_host}"; fi
        if [ -n "$proxy_pass" ]; then echo "::add-mask::${proxy_pass}"; fi
        unset proxy_host proxy_pass proxy_user_info
      fi
      echo "  ✓ Set ${key_name}"
    fi
  done
fi

echo "🕷️ Scraping ${STATE} (with retries + DNS override)..."
exit_code=1

# --fastmode sets requests_per_minute=0 (unlimited) in openstates-core's
# Scraper.__init__, unconditionally overriding any per-state SCRAPELIB_RPM
# setting -- confirmed via a local test run (2026-07-24) that NH's server
# (gc.nh.gov) starts dropping connections under fastmode's unthrottled burst
# pattern even with SCRAPELIB_RPM set in scrapers/nh/__init__.py, because
# fastmode ignores it entirely. Dropping --fastmode for NH restores the
# framework default of 60 RPM (1 req/sec), which a per-state RPM setting can
# then actually take effect on top of.
#
# AZ: --fastmode also makes scrapelib read its cache (cache_write_only=False),
# and scrapelib keys a cached GET by URL alone. The AZ scraper GETs
# https://www.azleg.gov/bills/, POSTs the session to setsession.php, then GETs
# /bills/ again to check the switch; under fastmode that second GET is the
# cached first page (the site's default session), so every non-default session
# fails "Session ID not in bill list" (57th-1st-regular, 58th-1st-regular;
# found 2026-12-05, same failure from the home runner and through the proxy).
#
# WI, AK: their sites answer 429 to fastmode's unthrottled requests, from
# GitHub's runners and from the home runner alike. WI 2025 (docs.legis.wisconsin.gov)
# got 429s on fiscal-estimate pages in every attempt, 12-08 to 12-10; on the home
# runner (2026-12-10) it peaked at 407 requests in one minute. AK 34 (akleg.gov) got
# 429s within minutes on 12-07 to 12-09. Without fastmode both run at the framework
# default of 60 RPM (1 req/sec).
FASTMODE_FLAG="--fastmode"
if [ "${STATE}" = "nh" ] || [ "${STATE}" = "az" ] || [ "${STATE}" = "wi" ] || [ "${STATE}" = "ak" ]; then
  FASTMODE_FLAG=""
fi

# WI: 60 RPM isn't enough either. docs.legis.wisconsin.gov answers 429 after about
# 230-260 requests in any 5 minutes, whatever the rate (2026-12-11 run 48888210905
# at ~55 RPM: refused after 186-262 GETs in each attempt; 12-10 at ~100 RPM: after
# 262). 40 RPM stays under it (200 per 5 minutes). scrapelib's default waits of
# 10/20/40 s are shorter than the window, so one refused page ended each attempt;
# --retry_wait 60 gives 60/120/240 s (7 minutes), which outlasts it. (--retries
# would do nothing: openstates-core reads SCRAPELIB_RETRY_ATTEMPTS, not the
# SCRAPELIB_RETRIES it sets.) robots.txt sets no crawl delay (checked 2026-12-12).
RATE_FLAGS=()
if [ "${STATE}" = "wi" ]; then
  RATE_FLAGS=(--rpm 40 --retry_wait 60)
fi

# Seconds to wait after a failed pull with no local image, before the 2nd and 3rd try: long
# enough to ride out a short Docker Hub outage.
PULL_WAITS=(${SCRAPE_PULL_WAITS:-60 180})
for i in 1 2 3; do
  echo "::group::📥 docker pull ${DOCKER_IMAGE}"
  PULL_LOG="_working/docker-pull.log"
  if docker pull ${DOCKER_IMAGE} 2>&1 | tee "$PULL_LOG"; then PULLED=true; else PULLED=false; fi
  echo "::endgroup::"
  # A failed pull is fine when the image is already on this machine (that is how MA ran on
  # Ida before the ghcr.io login). Without it nothing can run: say why, and let the job go
  # red (action.yml) rather than pass on the nightly release's older data.
  FAILURE_TYPE_OVERRIDE=""
  if [ "$PULLED" = "false" ]; then
    # Docker's reason, short enough for the 200-character summary: no URLs or digest, and
    # of a long one the end, where the cause is. Never written to $SCRAPE_LOG: the checks on
    # that log would take the registry's "403" for a block by the state's site.
    PULL_REASON="$(tail -n 1 "$PULL_LOG" | sed -E 's/^Error response from daemon: //; s/(Get|Head) "[^"]*": //g; s/@sha256:[0-9a-f]+//g')"
    if [ "${#PULL_REASON}" -gt 120 ]; then PULL_REASON="...${PULL_REASON: -117}"; fi
    PULL_ERROR="could not pull ${DOCKER_IMAGE%%@*}: ${PULL_REASON}"
    if docker image inspect ${DOCKER_IMAGE} >/dev/null 2>&1; then
      echo "::warning title=docker pull failed::${PULL_ERROR}. Using the copy already on this machine."
    else
      FAILURE_TYPE_OVERRIDE="I1_NO_IMAGE"
      echo "⚠️ ${PULL_ERROR} (try $i of 3)"
      PULL_WAIT="${PULL_WAITS[$((i - 1))]:-}"
      if [ "$i" -lt 3 ] && [ -n "$PULL_WAIT" ]; then sleep "$PULL_WAIT"; fi
      continue
    fi
  fi
  if docker run \
      --dns 8.8.8.8 --dns 1.1.1.1 \
      -v "$(pwd)/_working/_data":/opt/openstates/openstates/_data \
      -v "$(pwd)/_working/_cache":/opt/openstates/openstates/_cache \
      "${DOCKER_ENV_FLAGS[@]+"${DOCKER_ENV_FLAGS[@]}"}" \
      ${DOCKER_IMAGE} \
      ${STATE} "${SCRAPER_ARGS[@]}" --scrape ${FASTMODE_FLAG} "${RATE_FLAGS[@]+"${RATE_FLAGS[@]}"}" 2>&1 | LC_ALL=C sed -u -E -f "$MASK_IP" | tee -a "$SCRAPE_LOG" | LC_ALL=C awk -f "$FOLD_LOG"
  then
    exit_code=0
    break
  fi
  echo "⚠️ scrape attempt $i failed; sleeping 20s..." | tee -a "$SCRAPE_LOG"
  sleep 20
done

# Stop the incremental auto-save now that the scrape itself is done (success
# or not) -- the final wipe/rebuild block below is the authoritative save from
# here on, and shouldn't race with a background auto-save mid-commit.
echo "🛑 Stopping incremental auto-save..."
rm -f "$AUTOSAVE_FLAG"
kill "$AUTOSAVE_PID" 2>/dev/null || true
sleep 1
kill -9 "$AUTOSAVE_PID" 2>/dev/null || true
wait "$AUTOSAVE_PID" 2>/dev/null || true
echo "✅ Incremental auto-save stopped"

# Only replace existing data + rebuild the fallback tarball when the scrape
# actually succeeded (exit_code 0). A retry-exhausted failure (e.g. rate
# limiting, a block) can still leave a handful of jurisdiction/organization
# files on disk from before it died — COUNT_JSON alone can't tell that apart
# from a real successful scrape, and treating it as "good" wholesale-deletes
# real historical data and overwrites the nightly fallback release with the
# same partial output, destroying the safety net for future failed runs too.
JSON_DIR="_working/_data/${STATE}"
if [ -d "$JSON_DIR" ]; then
  COUNT_JSON=$(find "$JSON_DIR" -type f -name '*.json' | wc -l | tr -d ' ')
else
  COUNT_JSON=0
fi
echo "Found ${COUNT_JSON} JSON files in $JSON_DIR"

# The shrink guard. exit_code == 0 only means the docker scraper didn't crash -- it does NOT
# mean this run produced a complete dataset. A run cut short (cancelled and replaced by a
# short-lived one, or a retry that returns less than an earlier attempt) can still exit 0 with a
# handful of real files: IL (a single run's last retry produced ~4k files after auto-save had
# already captured ~19k) and FL (a fresh run after a cancelled 6-hour one "succeeded" with a
# fraction of a full scrape). Taking such a scrape as complete would replace a good dataset with
# a small one.
#
# The rule: a scrape may be up to 25 bills or 2% (whichever is more) below the last scrape that
# lost nothing, before we hold it. That last scrape is "the base": the base moves up only on a
# complete scrape with no drop (or a gain). A scrape that drops within the tolerance is accepted,
# but the base stays, so several small drops in a row add up and are held once their total passes
# the tolerance (Ruth, 2027-01-02).
#
# Until 2027-01 the comparison was with _data/<state> itself: the last complete scrape plus every
# auto-save since, this run's own included. Once an identifier changed or left the site it stayed
# in that folder, and every later night was refused though the site had lost nothing (2027-01-01:
# NV 1,031 fresh against 1,186 in the folder; IA 4,250 against 4,252; PA 5,282 against 5,290).
#
# Where the base comes from, first found wins:
#   1. .windycivi/shrink_guard.json in the checkout ("base"), kept up to date below and committed
#      with every scrape;
#   2. the nightly release's tarball (action.yml downloads it into SCRAPE_BASELINE_TGZ when the
#      state file is missing: a repo's first night after this change). Only an accepted scrape
#      makes that tarball, so it is the last complete scrape;
#   3. _data/<state> itself (the old comparison, which holds more often), when neither exists.
# With none of them (a new repo) there is nothing to compare with, and the scrape is accepted.
EXISTING_DIR="${OUTPUT_DIR}/_data/${STATE}"
GUARD_FILE="${OUTPUT_DIR}/.windycivi/shrink_guard.json"

# OpenStates assigns a fresh random UUID to every bill file on every scrape, so files can't be
# counted: distinct `identifier` fields of bill_*.json are. (vote_event/person/organization/
# jurisdiction objects have their own unrelated `identifier` fields, so they stay out.)
count_distinct_identifiers() {
  local dir="$1"
  if [ -d "$dir" ]; then
    # One jq invocation per file (not a single batched xargs call) so a lone
    # malformed/truncated bill_*.json can't take the whole count down with it --
    # confirmed for real: xargs propagates a single jq parse failure as exit 123,
    # which under this script's `set -euo pipefail` silently aborted the entire
    # step (including this function's caller), blocking a perfectly good commit.
    find "$dir" -type f -name 'bill_*.json' -print0 2>/dev/null \
      | xargs -0 -I{} sh -c 'jq -r ".identifier // empty" "$1" 2>/dev/null || true' _ {} \
      | sort -u | wc -l | tr -d ' '
  else
    echo 0
  fi
}

# Sets BASE (a number, or empty), BASE_AT and BASE_FROM.
BASE=""; BASE_AT=""; BASE_FROM=""
find_base() {
  local n tmp
  if [ -f "$GUARD_FILE" ] && n="$(jq -er '.base.bills | select(type == "number" and . >= 0) | floor' "$GUARD_FILE" 2>/dev/null)"; then
    BASE="$n"; BASE_AT="$(jq -r '.base.at // ""' "$GUARD_FILE" 2>/dev/null || true)"
    BASE_FROM=".windycivi/shrink_guard.json${BASE_AT:+, ${BASE_AT}}"
    return
  fi
  if [ -n "${SCRAPE_BASELINE_TGZ:-}" ] && [ -f "${SCRAPE_BASELINE_TGZ}" ]; then
    tmp="$(mktemp -d)"
    if tar xzf "$SCRAPE_BASELINE_TGZ" -C "$tmp" 2>/dev/null; then
      n="$(count_distinct_identifiers "$tmp")"
      if [ "$n" -gt 0 ]; then
        BASE="$n"; BASE_FROM="the nightly release's tarball"
        rm -rf "$tmp"; return
      fi
    fi
    rm -rf "$tmp"
  fi
  n="$(count_distinct_identifiers "$EXISTING_DIR")"
  if [ "$n" -gt 0 ]; then
    BASE="$n"; BASE_FROM="_data/${STATE}: no record of an earlier complete scrape, so every copy in the folder counts"
  fi
}

# Bills whose page failed to load this run, as the scrape log names them. These keep their file
# and never count as gone (merge_scrape.sh). Only two openstates lines name the bill, both seen on
# PA every night: "ERROR openstates: Bill HB 504 did not scrape due to the page scraping error.
# Skip" and "WARNING openstates: Skipping SB 836 https://..., No title found". A scraper that fails
# a page without naming the bill in its log can't be told apart from a bill gone from the site's
# list: such a bill counts as missing, and goes only after 3 complete scrapes in a row without it.
failed_ids() {
  sed -n -E \
    -e 's/.*[[:space:]]Bill (.+) did not scrape due to .*/\1/p' \
    -e 's/.*[[:space:]]Skipping (.+) https?:\/\/.*/\1/p' \
    "$SCRAPE_LOG" 2>/dev/null | sed -E 's/[[:space:]]+$//' | sort -u || true
}

# The merge, for an accepted or a held scrape. Reads and writes the streaks in $GUARD_FILE.
# -> 0 when merged.
GUARD_TMP="$(mktemp -d)"
merge_into_data() {  # <accepted|held>
  mkdir -p "$EXISTING_DIR" "$(dirname "$GUARD_FILE")"
  jq -r '.missing // {} | to_entries[] | .key as $s | .value | to_entries[] | [$s, .key, (.value | tostring)] | @tsv' \
    "$GUARD_FILE" > "$GUARD_TMP/streaks_in.tsv" 2>/dev/null || : > "$GUARD_TMP/streaks_in.tsv"
  failed_ids > "$GUARD_TMP/failed.txt"
  bash "${SCRIPT_DIR}/merge_scrape.sh" "$1" "$JSON_DIR" "$EXISTING_DIR" \
    "$GUARD_TMP/streaks_in.tsv" "$GUARD_TMP/failed.txt" "$GUARD_TMP/streaks_out.tsv"
}
# Writes $GUARD_FILE: <base bills or ""> <base at> and the streaks from the merge.
write_guard_file() {
  local streaks="{}"
  if [ -f "$GUARD_TMP/streaks_out.tsv" ]; then
    streaks="$(jq -R -s 'split("\n") | map(select(. != "") | split("\t")) |
      reduce .[] as $r ({}; .[$r[0]][$r[1]] = ($r[2] | tonumber))' "$GUARD_TMP/streaks_out.tsv")"
  fi
  jq -n --arg bills "$1" --arg at "$2" --arg run "${GITHUB_RUN_ID:-}" --argjson missing "$streaks" \
    '{base: (if $bills == "" then null else {bills: ($bills | tonumber), at: $at, run_id: $run} end),
      missing: $missing}' > "${GUARD_FILE}.tmp" && mv "${GUARD_FILE}.tmp" "$GUARD_FILE"
}

HELD=false
FRESH_IDENTIFIERS=0
if [ "$exit_code" -eq 0 ] && [ "$COUNT_JSON" -gt 0 ]; then
  FRESH_IDENTIFIERS=$(count_distinct_identifiers "$JSON_DIR")
  find_base
  if [ -z "$BASE" ]; then
    echo "🧮 Shrink guard: this scrape has ${FRESH_IDENTIFIERS} bills, and there is no earlier complete scrape to compare with: accepted. The base is now ${FRESH_IDENTIFIERS}."
  else
    # Up to 25 bills or 2% (rounded up), whichever is more.
    ALLOWED_DROP=$(( (BASE * 2 + 99) / 100 ))
    [ "$ALLOWED_DROP" -ge 25 ] || ALLOWED_DROP=25
    SHRINK_LIMIT=$(( BASE - ALLOWED_DROP ))
    # A scrape with no bills at all is never complete when the base had some, however small.
    if [ "$FRESH_IDENTIFIERS" -lt "$SHRINK_LIMIT" ] || { [ "$FRESH_IDENTIFIERS" -eq 0 ] && [ "$BASE" -gt 0 ]; }; then
      HELD=true; VERDICT="held. The base stays ${BASE}."
    elif [ "$FRESH_IDENTIFIERS" -ge "$BASE" ]; then
      VERDICT="accepted. It lost nothing, so the base is now ${FRESH_IDENTIFIERS}."
    else
      VERDICT="accepted. It is $(( BASE - FRESH_IDENTIFIERS )) below the base, so the base stays ${BASE}."
    fi
    echo "🧮 Shrink guard: this scrape has ${FRESH_IDENTIFIERS} bills; the base (the last complete scrape that lost nothing) has ${BASE} (from ${BASE_FROM}). A scrape may be up to 25 bills or 2% (whichever is more) below it: ${ALLOWED_DROP} here, so the limit is ${SHRINK_LIMIT}: ${VERDICT}"
  fi
fi

if [ "$HELD" = "true" ]; then
  # Held: not a complete scrape, so no tarball, the nightly release untouched, the base kept. But
  # its files are the newest copies there are, so they are merged in: each bill it has replaces
  # all its older copies, and a bill it lacks keeps only its newest older copy (merge_scrape.sh).
  # Before 2027-01 a held night left the auto-saves' extra copies and lost the files written after
  # the last auto-save. The commit step gives this commit its own subject ("🧩 Merged scrape data
  # for <state> after shrink") and "Scrape-Complete: no".
  echo "⚠️ Held: ${FRESH_IDENTIFIERS} bills is below the limit of ${SHRINK_LIMIT} (the base has ${BASE}). Not taken as a complete scrape; merging its files into _data/${STATE}." >&2
  FAILURE_TYPE_OVERRIDE="P1_SHRINKING_OUTPUT"
  if merge_into_data held; then
    case "$BASE_FROM" in
      .windycivi/*) write_guard_file "$BASE" "$BASE_AT" ;;
      # From the tarball: record it, so the next night compares with the same number.
      "the nightly release's tarball") write_guard_file "$BASE" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ;;
      # From the folder: every copy counted, not a complete scrape. Not recorded as a base (the
      # streaks are), so the next night looks for a record or a tarball again. Until one of them
      # exists (or the base is set by hand in .windycivi/shrink_guard.json), such a repo can stay
      # held, with its scrapes merged in each night.
      *) write_guard_file "" "" ;;
    esac
    if [ -n "${GITHUB_ENV:-}" ]; then
      echo "SCRAPE_MERGED_DATA=true" >> "$GITHUB_ENV"
    fi
  else
    echo "::warning::${STATE}: the held scrape couldn't be merged into _data/${STATE}; it is left as the auto-saves left it."
  fi
  COUNT_JSON=0  # so the summary/downstream logic reports this as "nothing new," not a success
elif [ "$exit_code" -eq 0 ] && [ "$COUNT_JSON" -gt 0 ]; then
  # Accepted: a complete scrape. _data/<state> becomes this scrape, one file per bill: older copies
  # go, and so do bills gone from the site, but only once 3 complete scrapes in a row have lacked
  # them. Until then, and whenever a bill's page failed to load this run, it keeps its newest copy
  # (merge_scrape.sh). This used to be a wipe and copy, which dropped every bill the scrape lacked
  # that night, a failed page included (PA: 4-12 a night).
  mkdir -p "${OUTPUT_DIR}/_data/${STATE}"
  if ! merge_into_data accepted; then
    echo "::warning::${STATE}: merge_scrape.sh failed; replacing _data/${STATE} with this scrape as before (wipe and copy)."
    rm -rf "${OUTPUT_DIR}/_data/${STATE}"
    mkdir -p "${OUTPUT_DIR}/_data/${STATE}"
    if command -v rsync >/dev/null 2>&1; then
      rsync -a "$JSON_DIR/" "${OUTPUT_DIR}/_data/${STATE}/"
    else
      cp -r "$JSON_DIR"/* "${OUTPUT_DIR}/_data/${STATE}/" 2>/dev/null || true
    fi
    : > "$GUARD_TMP/streaks_out.tsv"
  fi
  COPIED_COUNT=$(find "${OUTPUT_DIR}/_data/${STATE}" -type f -name '*.json' 2>/dev/null | wc -l | tr -d ' ')
  echo "✅ ${COPIED_COUNT} scraped files in ${OUTPUT_DIR}/_data/${STATE}/"
  # The base moves up only on a scrape that lost nothing.
  if [ -z "$BASE" ] || [ "$FRESH_IDENTIFIERS" -ge "$BASE" ]; then
    write_guard_file "$FRESH_IDENTIFIERS" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  else
    case "$BASE_FROM" in
      .windycivi/*) write_guard_file "$BASE" "$BASE_AT" ;;
      "the nightly release's tarball") write_guard_file "$BASE" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ;;
      # The folder's count isn't a complete scrape's; this scrape is.
      *) write_guard_file "$FRESH_IDENTIFIERS" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" ;;
    esac
  fi
  # _data/<state> is now this whole scrape (with the bills it keeps for now), so the commit step
  # merges with merge_keep_scrape.sh's exact mode. Set only here: on a hold, a failure or a quiet
  # session the folder isn't this run's alone, and exact would undo whatever was pushed to it
  # during the run.
  if [ -n "${GITHUB_ENV:-}" ]; then
    echo "SCRAPE_REPLACED_DATA=true" >> "$GITHUB_ENV"
  fi

  # The tarball for the nightly release and the date-stamped archive: this scrape's own files, as
  # scraped, nothing kept from earlier. Built from a copy rather than $JSON_DIR. Two reasons: (1)
  # $JSON_DIR is written by the scraper Docker container as root, so chmod-ing it as the non-root
  # runner user fails with "Operation not permitted" and (under set -e) silently kills the rest of
  # the script. (2) Building from the copy also sidesteps GNU tar's --mode flag, which macOS's
  # built-in BSD tar (self-hosted Mac runners) doesn't support and fails on silently.
  TAR_DIR="${WORKING_DIR}/_working/_tarball"
  rm -rf "$TAR_DIR"; mkdir -p "$TAR_DIR"
  if command -v rsync >/dev/null 2>&1; then
    rsync -a "$JSON_DIR/" "$TAR_DIR/"
  else
    cp -r "$JSON_DIR"/* "$TAR_DIR/" 2>/dev/null || true
  fi
  chmod -R 755 "$TAR_DIR"
  tar zcf scrape-snapshot-nightly.tgz -C "$TAR_DIR" .
  rm -rf "$TAR_DIR"
  cp scrape-snapshot-nightly.tgz "${OUTPUT_DIR}/scrape-snapshot-nightly.tgz"
  echo "✅ Created local scrape tarball"
elif [ "$COUNT_JSON" -gt 0 ]; then
  echo "⚠️ Scrape failed (exit code ${exit_code}) despite ${COUNT_JSON} partial JSON file(s) on disk; discarding partial output and using nightly fallback."
else
  echo "ℹ️ No new files found; will use nightly fallback."
fi

# Do not fail the job; proceed with fallback or partial data
if [ $exit_code -ne 0 ]; then
  echo "Warning: Scrape step exited non-zero; continuing with fallback/nightly artifact." >&2
fi

# Parse scrape log and create summary JSON
SUMMARY_FILE="${OUTPUT_DIR}/scrape-summary.json"

# Object counts from os-update's final report. It prints one block per run, headed
# "<state> (scrape)", with an "objects:" list per scraper ("bills scrape:", "votes
# scrape:", ...). Sum each type over the scrapers of the LAST block: a retry prints a
# new block, and with two scrapers both can report vote_events (the bills scraper's
# and the votes scraper's), so "last matching line" would undercount.
report_count() {  # <object type>
  awk -v st="$STATE" -v t="$1" '
    index($0, st " (") == 1 { n = 0 }
    $1 == t ":" && $2 ~ /^[0-9]+$/ { n += $2 }
    END { print n + 0 }' "$SCRAPE_LOG" 2>/dev/null || echo 0
}
# Main data objects
BILL_COUNT=$(report_count bill)
VOTE_EVENT_COUNT=$(report_count vote_event)
EVENT_COUNT=$(report_count event)

# Metadata objects
JURISDICTION_COUNT=$(report_count jurisdiction)
ORG_COUNT=$(report_count organization)

# The first N lines of stdin. Unlike head it reads all of its input, so the command
# writing to it never gets SIGPIPE: under pipefail, `echo "$ALL" | head -10` fails once
# the text is bigger than a pipe (64 KB), and in an assignment that ends the script. NY,
# CA and WI log that many warnings: their runs died here, before scrape-summary.json and
# .windycivi/warning_history.json were written (found 2026-12-15).
first() { awk -v n="$1" 'NR <= n'; }

# Extract duration from "duration: H:MM:SS" pattern (bills scrape)
DURATION=$(grep -A2 'bills scrape:' "$SCRAPE_LOG" 2>/dev/null | grep -oE 'duration:\s*[0-9:.]+' | grep -oE '[0-9:.]+$' | first 1 || echo "unknown")

# Extract errors - look for Python tracebacks and exceptions
# First, find traceback blocks (multi-line)
TRACEBACKS=$(grep -A 10 '^Traceback (most recent call last):' "$SCRAPE_LOG" 2>/dev/null | first 30 || echo "")

# Find exception lines (but exclude common retry/resolved messages and INFO level logs)
EXCEPTIONS=$(grep -iE '^\w+Error:|^\w+Exception:|^\w+Warning:' "$SCRAPE_LOG" 2>/dev/null | \
  grep -vE '(retry|retrying|resolved|recovered|succeeded after|^\d+:\d+:\d+ INFO)' | first 10 || echo "")

# Find other error indicators (ERROR/EXCEPTION/TRACEBACK in caps, exclude INFO logs and "failed" in vote messages)
# Only match actual error keywords in caps, not "failed" in vote outcomes
# Exclude ALL lines that contain " INFO " (case-insensitive) to filter out informational logs
# Also exclude "SKIPPED BILL:" -- those are surfaced separately below as their own
# distinct summary section, not lumped in with generic errors (a scraper choosing to
# skip one item and continue is expected behavior, not a fault).
OTHER_ERRORS=$(grep -E '(ERROR|EXCEPTION|TRACEBACK|AssertionError|TimeoutError|ConnectionError|HTTPError)' "$SCRAPE_LOG" 2>/dev/null | \
  grep -viE '( INFO |scrape attempt|retry|retrying|resolved|recovered|succeeded|SKIPPED BILL)' | \
  first 10 || echo "")

# Scraper-logged WARNING-level lines (self.warning() in any scraper -- every scraper
# routes through logging.getLogger("openstates"), confirmed in openstates-core's
# openstates/scrape/base.py, so the formatted level token is always the literal,
# uppercase word "WARNING" regardless of the scraper's own message text). Found via
# MA: self.warning("Server Error on {}") was silently dropping ~210 bills per run for
# over a month while the run still exited 0 and reported GHA "success" -- neither
# EXCEPTIONS above (anchored on "Word+Error:", a different shape: a raw/unhandled
# exception repr, not a logger-formatted line) nor OTHER_ERRORS (case-sensitive
# "ERROR", which "Server Error"'s mixed-case "Error" never matches) ever saw it.
# Deliberately a SEPARATE counter from error_count, not folded in -- WARNING is a
# different severity than ERROR by construction (self.logger.warning vs .error), and
# conflating them would hide exactly the "ran clean but quietly dropped data" signal
# this exists to surface. Same exclusions as OTHER_ERRORS (retries, already-resolved,
# INFO lines, and SKIPPED BILL -- which also logs via self.warning() and already has
# its own dedicated counter below) so this doesn't double-count expected noise.
# Full filtered set first (for an accurate count), display items truncated separately --
# WARNING_ITEMS below is head-10'd for the JSON preview, so counting from it would cap
# at 10 regardless of the real total (MA's real count was 214).
_WARNING_LINES_ALL=$(grep -E '\bWARNING\b' "$SCRAPE_LOG" 2>/dev/null | \
  grep -viE '( INFO |scrape attempt|retry|retrying|resolved|recovered|succeeded|SKIPPED BILL)' || echo "")
WARNING_ITEMS=$(echo "$_WARNING_LINES_ALL" | first 10)
# Same double-print pitfall as SKIPPED_COUNT below: count from the already-filtered
# variable via `grep -c .` rather than piping grep -c straight after the exclusion
# grep, which would print "0" on a zero-match stream AND trigger any `|| echo "0"`
# fallback, corrupting the value into "0\n0".
WARNING_COUNT=$(echo "$_WARNING_LINES_ALL" | grep -c . 2>/dev/null || true)
WARNING_COUNT=${WARNING_COUNT:-0}
# An empty $_WARNING_LINES_ALL still has one "line" (echo of an empty string), which
# grep -c . (requiring at least one character) correctly reports as 0 -- but guard
# explicitly since this value lands directly in JSON below, not past a truthiness check.
if [ -z "$_WARNING_LINES_ALL" ]; then
  WARNING_COUNT=0
fi

# Items a scraper deliberately skipped (logged some other independent item's fetch
# failed after exhausting retries) and will pick up again on the next scheduled run --
# distinct from OTHER_ERRORS above, which is stuff that actually needs attention.
# "SKIPPED BILL:" is a convention, not enforced by any schema -- any scraper can opt in
# by logging a line with that exact prefix (see fl/bills.py's HouseFetchResilientPage
# for the originating example).
SKIPPED_ITEMS=$(grep 'SKIPPED BILL:' "$SCRAPE_LOG" 2>/dev/null | first 10 || echo "")
# grep -c always prints a count to stdout, including "0" -- but it also
# exits 1 whenever the count is zero (its normal "no match" signal), which
# is the case for every state except FL right now. `|| echo "0"` looked
# like a safe fallback but actually double-fires here: grep's own "0" and
# the fallback's "0" both land in the variable ("0\n0"), corrupting the
# JSON built from it below. `|| true` avoids the double-print; the
# parameter expansion below still covers a genuinely-empty/unset case.
SKIPPED_COUNT=$(grep -c 'SKIPPED BILL:' "$SCRAPE_LOG" 2>/dev/null || true)
SKIPPED_COUNT=${SKIPPED_COUNT:-0}

# Combine errors, prioritizing tracebacks. With no image to run, the pull's own error is the
# reason, whatever an earlier attempt left in the log.
if [ "${FAILURE_TYPE_OVERRIDE:-}" = "I1_NO_IMAGE" ]; then
  ERRORS="$PULL_ERROR"
elif [ -n "$TRACEBACKS" ]; then
  ERRORS="$TRACEBACKS"
elif [ -n "$EXCEPTIONS" ]; then
  ERRORS="$EXCEPTIONS"
else
  ERRORS="$OTHER_ERRORS"
fi

# One-line, human-readable summary of what actually went wrong -- independent of
# FAILURE_TYPE below. FAILURE_TYPE is a best-effort regex guess (bucketing into
# N1/H3/S4/etc.) used for fleet-wide dashboard filtering, and a loose regex can
# guess wrong (e.g. a bill numbered "429" false-matching the rate-limit check).
# A wrong bucket silently misdirects triage -- the ::warning:: annotation
# downstream used to show only the bucket name, so a misclassified failure read
# as "rate limited" when it was actually an unhandled KeyError needing a real
# code fix. The raw exception line is never wrong, so it's always surfaced
# alongside the bucket, not instead of it. For a traceback, the last line is the
# actual "ExceptionType: message" -- the header "Traceback (most recent call
# last):" line is not useful on its own. Collapsed to one line and truncated so
# it's safe to embed in a GHA ::warning::/::error:: annotation (which breaks on
# embedded newlines) and doesn't blow up the summary.
# `|| true`: with no error lines at all, grep -v selects nothing and exits 1, which
# under `set -euo pipefail` ended the whole script right here -- so a clean scrape
# wrote no scrape-summary.json and no warning_history entry (seen on OH's
# 2026-11-27 run: the log stops at "Created local scrape tarball").
ERROR_SUMMARY=$(echo "$ERRORS" | { grep -v '^\s*$' || true; } | tail -1 | tr '\n' ' ' | cut -c1-200)
# TRACEBACKS keeps only 11 lines of each traceback (and 30 in all), so a deeper one lost its last
# line, and error_summary was a frame line: nc-2025, run 53142273486 (2027-01-01), recorded
# "    report = do_update(args, other, juris)". So for a traceback, take the exception line from the
# log itself: the first unindented line after the frames, if it reads "Name: message" (the last
# traceback's, when there are several).
if [ "${FAILURE_TYPE_OVERRIDE:-}" != "I1_NO_IMAGE" ] && [ -n "$TRACEBACKS" ]; then
  LAST_EXCEPTION=$(awk '
    /^Traceback \(most recent call last\):/ { tb = 1; next }
    tb && (/^[ \t]/ || /^$/) { next }
    tb { if ($0 ~ /^[A-Za-z_][A-Za-z0-9_.]*(: |$)/) last = $0; tb = 0 }
    END { print last }' "$SCRAPE_LOG" 2>/dev/null || true)
  [ -z "$LAST_EXCEPTION" ] || ERROR_SUMMARY=$(printf '%s' "$LAST_EXCEPTION" | cut -c1-200)
fi

# Count unique error occurrences (rough estimate)
if [ "${FAILURE_TYPE_OVERRIDE:-}" = "I1_NO_IMAGE" ]; then
  ERROR_COUNT=1
elif [ -n "$TRACEBACKS" ]; then
  # Same grep -c double-print pitfall as SKIPPED_COUNT above: if TRACEBACKS
  # somehow doesn't literally contain any of these keywords, grep -c prints
  # "0" AND exits 1, triggering "|| echo 1" too -- corrupting this into
  # "0\n1" instead of a single value.
  ERROR_COUNT=$(echo "$TRACEBACKS" | grep -c 'Traceback\|Error\|Exception' 2>/dev/null || true)
  ERROR_COUNT=${ERROR_COUNT:-1}
elif [ -n "$EXCEPTIONS" ]; then
  ERROR_COUNT=$(echo "$EXCEPTIONS" | wc -l | tr -d ' ')
else
  ERROR_COUNT=$(echo "$OTHER_ERRORS" | wc -l | tr -d ' ')
fi

# Classify failure type (see scrape-failure-types.md for full reference)
# Grep the log file directly — avoids broken-pipe errors from piping large variables through echo.
IS_ACTIVE_BLOCK="false"

if [ -n "${FAILURE_TYPE_OVERRIDE:-}" ]; then
  FAILURE_TYPE="$FAILURE_TYPE_OVERRIDE"
elif [ "$exit_code" -eq 0 ]; then
  FAILURE_TYPE="NONE"
elif grep -qE "were reported by .*get_session_list\(\) but were not found" "$SCRAPE_LOG" 2>/dev/null; then
  # The site lists a session the scraper's jurisdiction doesn't have yet (nc-2025, run 53142273486,
  # 2027-01-01: "Session(s) 2027-2028 Session were reported by NorthCarolina.get_session_list() but
  # were not found in ..."). os-update checks this before it scrapes anything, whatever session it
  # was given, so no bill was fetched. First in the list: this message is exact, and the looser
  # checks below could match other lines of the log. The fix is the session added to the scraper
  # (upstream, or our patch).
  FAILURE_TYPE="S7_SESSION_LISTED_UNKNOWN"
  LISTED=$(sed -n 's/.*Session(s) \(.*\) were reported by .*get_session_list() but were not found.*/\1/p' "$SCRAPE_LOG" 2>/dev/null | tail -1 || true)
  ERROR_SUMMARY=$(printf "the site lists %s, which the scraper doesn't know yet" "${LISTED:-a session}" | cut -c1-200)
elif grep -qE "ConnectionRefusedError|Errno 111" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="N1_ACTIVE_BLOCK"
  IS_ACTIVE_BLOCK="true"
elif grep -qE "ConnectionResetError" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="N3_ACTIVE_BLOCK"
  IS_ACTIVE_BLOCK="true"
elif grep -qE "403.*(Forbidden|forbidden)|Forbidden.*403" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="H1_ACTIVE_BLOCK"
  IS_ACTIVE_BLOCK="true"
elif grep -qE "Name or service not known|nodename nor servname provided|EAI_NONAME" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="N4_DNS_FAILURE"
  IS_ACTIVE_BLOCK="true"
elif grep -qE "(^|[^0-9])429([^0-9]|$)|Too Many Requests" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="H3_RATE_LIMITED"
elif grep -qE "TimeoutError|ConnectTimeoutError|timed out|Errno 110|RemoteDisconnected|Connection aborted" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="N2_CONNECTIVITY"
elif grep -qE "(^|[^0-9])503([^0-9]|$)|Service Unavailable" "$SCRAPE_LOG" 2>/dev/null; then
  # Bare "503"/"429" used to match as a substring of anything -- including cache-busting
  # query params some scrapers append to every request URL (e.g. NH's `?x=<timestamp>`,
  # which routinely contains "503" purely by digit coincidence). Confirmed on NH
  # (2026-07-26 run 30184528088): every attempt actually failed with a plain
  # `ScrapeError: no objects returned` (S1_OUT_OF_SESSION), but got misclassified as
  # H4_SERVER_DOWN because the timestamp in every logged request URL happened to
  # contain "503". Requiring non-digit boundaries keeps a real "503"/"429" (surrounded
  # by spaces, punctuation, etc.) matching while rejecting digit-run coincidences.
  FAILURE_TYPE="H4_SERVER_DOWN"
elif grep -qE "ScrapeValueError|validation.*failed|failed.*validation" "$SCRAPE_LOG" 2>/dev/null; then
  # Check before H2 — ScrapeValueError is a specific openstates schema failure, not an auth issue.
  # Logs can contain "401" or "Unauthorized" incidentally (e.g. DC uses Authorization header)
  # and would otherwise be misclassified as H2_AUTH_FAILURE.
  FAILURE_TYPE="S6_VALIDATION"
elif grep -qE "401|Unauthorized" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="H2_AUTH_FAILURE"
elif grep -qE "ScrapeError.*no objects returned|no objects returned" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S1_OUT_OF_SESSION"
elif grep -qE "contains no matching files" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S2_OUT_OF_SESSION"
elif grep -qE "AssertionError.*[Ss]ession" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S3_SESSION_CONFIG"
elif grep -qE "KeyError" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S4_SITE_STRUCTURE"
elif grep -qE "ValueError|IndexError" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S5_SITE_STRUCTURE"
else
  FAILURE_TYPE="UNKNOWN"
fi

# Write summary JSON
cat > "$SUMMARY_FILE" <<EOF
{
  "state": "${STATE}",
  "session": "${SESSION}",
  "scrapers": "${SCRAPERS:-bills}",
  "exit_code": ${exit_code},
  "failure_type": "${FAILURE_TYPE}",
  "error_summary": $(echo "$ERROR_SUMMARY" | jq -R -s '. | rtrimstr("\n")'),
  "is_active_block": ${IS_ACTIVE_BLOCK},
  "objects": {
    "bill": ${BILL_COUNT:-0},
    "vote_event": ${VOTE_EVENT_COUNT:-0},
    "event": ${EVENT_COUNT:-0}
  },
  "metadata": {
    "jurisdiction": ${JURISDICTION_COUNT:-0},
    "organization": ${ORG_COUNT:-0}
  },
  "json_files": ${COUNT_JSON:-0},
  "duration": "${DURATION}",
  "error_count": ${ERROR_COUNT},
  "errors": $(echo "$ERRORS" | head -5 | jq -R -s 'split("\n") | map(select(. != ""))'),
  "skipped_count": ${SKIPPED_COUNT:-0},
  "skipped_items": $(echo "$SKIPPED_ITEMS" | head -5 | jq -R -s 'split("\n") | map(select(. != ""))'),
  "warning_count": ${WARNING_COUNT:-0},
  "warning_items": $(echo "$WARNING_ITEMS" | head -5 | jq -R -s 'split("\n") | map(select(. != ""))')
}
EOF

echo "📊 Scrape summary written to $SUMMARY_FILE"

# Durable history of this run's error/warning/skip counts, committed alongside
# _data/${STATE}/ in the same commit (action.yml adds .windycivi/ to the same
# `git add` as _data/) -- unlike scrape-summary.json above (a GitHub Actions
# artifact only, subject to the default ~90-day retention), this is a small,
# permanent, git-tracked file. Built specifically because pulling historical
# run logs for states like UT/DE/NH to check "was this scraper quietly
# dropping data weeks ago" hit exactly that retention wall (2026-10-02) --
# going forward, no state's warning history should be unrecoverable again.
# Keyed by calendar date (UTC); a same-day re-dispatch overwrites that day's
# entry rather than accumulating -- this is a per-run snapshot of counts, not
# an additive activity counter like format's action_log_files_created.
# failure_type/error_summary ride along too (same values written to
# scrape-summary.json above) so a daily digest can read one small committed
# file per state -- same no-API-calls, no-retention-risk shape the weekly
# scraper-health audit already relies on for new_bills_seen.
WARNING_HISTORY_FILE="${OUTPUT_DIR}/.windycivi/warning_history.json"
mkdir -p "$(dirname "$WARNING_HISTORY_FILE")"
TODAY_UTC="$(date -u +%Y-%m-%d)"
EXISTING_HISTORY="{}"
if [ -f "$WARNING_HISTORY_FILE" ]; then
  EXISTING_HISTORY="$(cat "$WARNING_HISTORY_FILE")"
fi
echo "$EXISTING_HISTORY" | jq \
  --arg today "$TODAY_UTC" \
  --argjson warning_count "${WARNING_COUNT:-0}" \
  --argjson error_count "${ERROR_COUNT:-0}" \
  --argjson skipped_count "${SKIPPED_COUNT:-0}" \
  --argjson sample_warnings "$(echo "$WARNING_ITEMS" | head -3 | jq -R -s 'split("\n") | map(select(. != ""))')" \
  --arg failure_type "${FAILURE_TYPE}" \
  --arg error_summary "${ERROR_SUMMARY}" \
  '.[$today] = {
     warning_count: $warning_count,
     error_count: $error_count,
     skipped_count: $skipped_count,
     sample_warnings: $sample_warnings,
     failure_type: $failure_type,
     error_summary: $error_summary
   }' > "${WARNING_HISTORY_FILE}.tmp" && mv "${WARNING_HISTORY_FILE}.tmp" "$WARNING_HISTORY_FILE"
echo "📈 Warning history updated: $WARNING_HISTORY_FILE"

# Export to GITHUB_ENV so downstream steps can read these without re-parsing the JSON file
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "SCRAPE_FAILURE_TYPE=${FAILURE_TYPE}" >> "$GITHUB_ENV"
  echo "SCRAPE_IS_ACTIVE_BLOCK=${IS_ACTIVE_BLOCK}" >> "$GITHUB_ENV"
  echo "SCRAPE_EXIT_CODE=${exit_code}" >> "$GITHUB_ENV"
  # Multiline-safe GITHUB_ENV form, though ERROR_SUMMARY is already collapsed to
  # one line above -- delimiter form costs nothing and guards against a future
  # change relaxing that guarantee.
  {
    echo "SCRAPE_ERROR_SUMMARY<<SCRAPE_ERROR_SUMMARY_EOF"
    echo "${ERROR_SUMMARY}"
    echo "SCRAPE_ERROR_SUMMARY_EOF"
  } >> "$GITHUB_ENV"
fi

exit $exit_code

