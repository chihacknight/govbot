#!/usr/bin/env bash
set -euo pipefail

# Resolved before the `cd` below: finds mask_ip.sed wherever the caller runs this from.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# California-specific scraper using MySQL dumps
# Usage: scrape-ca.sh <working_dir> <output_dir> <docker_image_tag> [session]
#   working_dir: Working directory for MySQL data
#   output_dir: Output directory for tarball
#   docker_image_tag: Docker image tag (defaults to 'latest')
#   session: Optional OpenStates session id (e.g. "20252026"); empty = OpenStates'
#            active sessions (see scrape.sh). CA has no separate votes scraper.

WORKING_DIR="${1:-$(pwd)}"
OUTPUT_DIR="${2:-$(pwd)}"
DOCKER_IMAGE_TAG="${3:-latest}"
SESSION="${4:-}"
STATE="ca"

# Lands inside a bash -c string below, so allow only what real session ids use.
if ! [[ "$SESSION" =~ ^[A-Za-z0-9._-]*$ ]]; then
  echo "Error: session '${SESSION}' may only contain letters, digits, '.', '_' and '-'" >&2
  exit 1
fi
SESSION_ARG="${SESSION:+ session=${SESSION}}"

# The download module loads only the newest daily file (a day's changes) unless it is given
# --year, which loads that year's full dump (pubinfo_<year>.zip). A two-year session such as
# 20252026 is in the full dump of its first year (pubinfo_2025.zip, 1.2 GB), not in a daily file:
# without --year the scrape finds "no objects" (CA 20252026, every run since 2026-12-08).
# The full dump is rebuilt once a week (Sunday evening Pacific), so a session loaded this way
# is only as fresh as the last dump: CA 20252026 (ended) runs monthly, on the 2nd
# (jurisdictions.yml), and CA 20272028 (daily) lags up to 6 days behind the legislature's site.
YEAR_ARG=""
if [[ "$SESSION" =~ ^([0-9]{4})[0-9]{4}$ ]]; then
  YEAR_ARG=" --year ${BASH_REMATCH[1]}"
fi

cd "$WORKING_DIR"
mkdir -p _working/_data _working/_cache mysql_data

# Log file to capture output
SCRAPE_LOG="${OUTPUT_DIR}/scrape-output.log"
> "$SCRAPE_LOG"

# Hides the runner's IP address if the scraper prints it ("external IP" lines: the image's
# usual entrypoint does; the --entrypoint /bin/bash runs below skip it today). Under pipefail
# a failing docker still fails the pipe. LC_ALL=C: BSD sed stops on a non-UTF-8 byte
# otherwise. See mask_ip.sed.
MASK_IP="${SCRIPT_DIR}/mask_ip.sed"

echo "🕷️ Scraping California (MySQL-based)..." | tee -a "$SCRAPE_LOG"

# Start MariaDB container (matches OpenStates docker-compose config)
echo "🐬 Starting MariaDB container..." | tee -a "$SCRAPE_LOG"
MYSQL_CONTAINER="ca-mysql-$(date +%s)"
docker run -d \
  --name "$MYSQL_CONTAINER" \
  -e MYSQL_ALLOW_EMPTY_PASSWORD=yes \
  -e MYSQL_DATABASE=capublic \
  -v "$(pwd)/mysql_data":/var/lib/mysql \
  mariadb:10.5 2>&1 | tee -a "$SCRAPE_LOG"

# Wait for MySQL to be ready
echo "⏳ Waiting for MySQL to initialize..." | tee -a "$SCRAPE_LOG"
sleep 15

# Use standard scraper image and install sqlalchemy at runtime.
# Since openstates-scrapers#6017 (2026-11-05) the image is built with uv, not Poetry: the
# environment is /opt/venv (on PATH), and it has no pip of its own, so packages go in with
# `uv pip install --python /opt/venv/bin/python`. The old /root/.cache/pypoetry/... paths are
# gone (CA 20252026's 2026-12-07 run failed with exit 127 on them).
echo "📥 Pulling scraper image..." | tee -a "$SCRAPE_LOG"
docker pull openstates/scrapers:${DOCKER_IMAGE_TAG} 2>&1 | tee -a "$SCRAPE_LOG" || true

# Step 1: Download CA MySQL data using the download module
echo "📥 Downloading California MySQL dumps${YEAR_ARG:+ (full dump for${YEAR_ARG#--year})} (installing dependencies first)..." | tee -a "$SCRAPE_LOG"
if docker run --rm \
  --link "$MYSQL_CONTAINER":mysql \
  -e MYSQL_HOST=mysql \
  -e MYSQL_USER=root \
  -e MYSQL_PASSWORD="" \
  -e MYSQL_DATABASE=capublic \
  --entrypoint /bin/bash \
  openstates/scrapers:${DOCKER_IMAGE_TAG} \
  -c "apt-get update -qq && apt-get install -y -qq pkg-config default-libmysqlclient-dev build-essential && uv pip install --quiet --python /opt/venv/bin/python 'sqlalchemy<2.0' pymysql mysqlclient && /opt/venv/bin/python -m scrapers.ca.download${YEAR_ARG}" 2>&1 | LC_ALL=C sed -u -E -f "$MASK_IP" | tee -a "$SCRAPE_LOG"
then
  echo "✅ CA data downloaded and loaded into MySQL" | tee -a "$SCRAPE_LOG"
else
  echo "⚠️ CA data download failed, continuing anyway..." | tee -a "$SCRAPE_LOG"
fi

# Step 2: Install dependencies and run CA scraper
exit_code=0
echo "🔧 Installing sqlalchemy and running CA scraper..." | tee -a "$SCRAPE_LOG"
if docker run --rm \
  --link "$MYSQL_CONTAINER":mysql \
  -e MYSQL_HOST=mysql \
  -e MYSQL_USER=root \
  -e MYSQL_PASSWORD="" \
  -e MYSQL_DATABASE=capublic \
  -v "$(pwd)/_working/_data":/opt/openstates/openstates/_data \
  -v "$(pwd)/_working/_cache":/opt/openstates/openstates/_cache \
  --entrypoint /bin/bash \
  openstates/scrapers:${DOCKER_IMAGE_TAG} \
  -c "apt-get update -qq && apt-get install -y -qq pkg-config default-libmysqlclient-dev build-essential && uv pip install --quiet --python /opt/venv/bin/python 'sqlalchemy<2.0' pymysql mysqlclient && /opt/venv/bin/os-update ca bills${SESSION_ARG} --scrape --fastmode" 2>&1 | LC_ALL=C sed -u -E -f "$MASK_IP" | tee -a "$SCRAPE_LOG"
then
  echo "✅ California scrape completed" | tee -a "$SCRAPE_LOG"
else
  exit_code=$?
  echo "⚠️ California scrape failed with exit code $exit_code" | tee -a "$SCRAPE_LOG"
fi

# Stop and remove MySQL container
echo "🧹 Cleaning up MySQL container..." | tee -a "$SCRAPE_LOG"
docker stop "$MYSQL_CONTAINER" 2>&1 | tee -a "$SCRAPE_LOG" || true
docker rm "$MYSQL_CONTAINER" 2>&1 | tee -a "$SCRAPE_LOG" || true

# Check if any files were scraped
JSON_DIR="_working/_data/${STATE}"
if [ -d "$JSON_DIR" ]; then
  COUNT_JSON=$(find "$JSON_DIR" -type f -name '*.json' | wc -l | tr -d ' ')
else
  COUNT_JSON=0
fi

echo "Found ${COUNT_JSON} JSON files for California" | tee -a "$SCRAPE_LOG"

# Bills only: a failed os-update still leaves the jurisdiction and organization files. CA 20252026's
# runs from 2026-12-08 on saved those 4 files and 0 bills, and they were copied with --delete and
# published as a fresh scrape. So copy and tar only when the scrape succeeded and saved a bill;
# otherwise make no tarball, and action.yml takes its fallback path ("📦 Nightly fallback").
BILL_JSON=0
[ -d "$JSON_DIR" ] && BILL_JSON=$(find "$JSON_DIR" -type f -name 'bill_*.json' | wc -l | tr -d ' ')

if [ "$exit_code" -eq 0 ] && [ "$BILL_JSON" -gt 0 ]; then
  # Copy files and create tarball (same as regular scrape.sh)
  mkdir -p "${OUTPUT_DIR}/_data/${STATE}"

  if command -v rsync >/dev/null 2>&1; then
    echo "🧹 Syncing scraped files (removing stale files)..."
    rsync -av --delete "$JSON_DIR/" "${OUTPUT_DIR}/_data/${STATE}/"
  else
    echo "🧹 Cleaning _data/${STATE}/ directory..."
    rm -rf "${OUTPUT_DIR}/_data/${STATE}"
    mkdir -p "${OUTPUT_DIR}/_data/${STATE}"
    find "$JSON_DIR" -type f -exec cp {} "${OUTPUT_DIR}/_data/${STATE}/" \;
  fi

  COPIED_COUNT=$(find "${OUTPUT_DIR}/_data/${STATE}" -type f -name '*.json' 2>/dev/null | wc -l | tr -d ' ')
  echo "✅ ${COPIED_COUNT} scraped files in ${OUTPUT_DIR}/_data/${STATE}/"
  # _data/ca is now this whole scrape, as after an accepted scrape.sh night: the commit says
  # Scrape-Complete: yes and merges with merge_keep_scrape.sh's exact mode. (CA has no shrink guard.)
  if [ -n "${GITHUB_ENV:-}" ]; then
    echo "SCRAPE_REPLACED_DATA=true" >> "$GITHUB_ENV"
  fi

  # Create tarball
  tar zcf scrape-snapshot-nightly.tgz --mode=755 -C "$JSON_DIR" .
  cp scrape-snapshot-nightly.tgz "${OUTPUT_DIR}/scrape-snapshot-nightly.tgz"
  echo "✅ Created local scrape tarball"
else
  echo "⚠️ CA scrape failed (exit code ${exit_code}) or saved no bills (${COUNT_JSON} files, ${BILL_JSON} bills);" \
       "copying nothing, so the run uses the nightly fallback." | tee -a "$SCRAPE_LOG"
fi

# Failure type, as scrape.sh sets it (its list starts near scrape.sh:540). "no objects returned" is
# S1_OUT_OF_SESSION there, which action.yml treats as benign (no warning). That fits only when no
# session is named: then OpenStates' active sessions really can be empty. When a session is named, an
# empty result means the session or its data is wrong (CA 20252026: the daily file has none of its
# bills), so it is S3_SESSION_CONFIG, which action.yml warns about.
# S7_SESSION_LISTED_UNKNOWN as in scrape.sh: the site lists a session the scraper doesn't know yet.
if [ "$exit_code" -eq 0 ] && [ "$BILL_JSON" -gt 0 ]; then
  FAILURE_TYPE="NONE"
elif grep -qE "were reported by .*get_session_list\(\) but were not found" "$SCRAPE_LOG" 2>/dev/null; then
  FAILURE_TYPE="S7_SESSION_LISTED_UNKNOWN"
elif grep -qE "no objects returned" "$SCRAPE_LOG" 2>/dev/null; then
  if [ -n "$SESSION" ]; then
    FAILURE_TYPE="S3_SESSION_CONFIG"
  else
    FAILURE_TYPE="S1_OUT_OF_SESSION"
  fi
else
  FAILURE_TYPE="UNKNOWN"
fi

# Parse logs and create summary (simplified for now)
BILL_COUNT=$(grep -oP '^\s*bill:\s*\K\d+' "$SCRAPE_LOG" 2>/dev/null | tail -1 || echo "0")
VOTE_EVENT_COUNT=$(grep -oP '^\s*vote_event:\s*\K\d+' "$SCRAPE_LOG" 2>/dev/null | tail -1 || echo "0")

cat > "${OUTPUT_DIR}/scrape-summary.json" <<EOF
{
  "state": "ca",
  "exit_code": ${exit_code},
  "failure_type": "${FAILURE_TYPE}",
  "objects": {
    "bill": ${BILL_COUNT:-0},
    "vote_event": ${VOTE_EVENT_COUNT:-0},
    "event": 0
  },
  "metadata": {
    "jurisdiction": 0,
    "organization": 0
  },
  "json_files": ${COUNT_JSON:-0},
  "duration": "unknown",
  "error_count": 0,
  "errors": []
}
EOF

echo "📊 CA scrape summary written" | tee -a "$SCRAPE_LOG"

# The durable per-day history scrape.sh keeps (see its WARNING_HISTORY_FILE comment), so the
# daily digest (actions/openstates-scrape-audits/daily-scraper-error-digest.py) sees CA's
# runs too: it reads failure_type from this committed file, and CA had none until 2026-12-15.
# This script doesn't count warnings; error_summary is the log's last error line.
WARNING_HISTORY_FILE="${OUTPUT_DIR}/.windycivi/warning_history.json"
mkdir -p "$(dirname "$WARNING_HISTORY_FILE")"
EXISTING_HISTORY="{}"
if [ -f "$WARNING_HISTORY_FILE" ]; then
  EXISTING_HISTORY="$(cat "$WARNING_HISTORY_FILE")"
fi
ERROR_SUMMARY="$({ grep -E 'ERROR|Traceback|Error:' "$SCRAPE_LOG" 2>/dev/null || true; } | tail -1 | cut -c1-200)"
if [ "$FAILURE_TYPE" = "S7_SESSION_LISTED_UNKNOWN" ]; then
  LISTED=$(sed -n 's/.*Session(s) \(.*\) were reported by .*get_session_list() but were not found.*/\1/p' "$SCRAPE_LOG" 2>/dev/null | tail -1 || true)
  ERROR_SUMMARY=$(printf "the site lists %s, which the scraper doesn't know yet" "${LISTED:-a session}" | cut -c1-200)
fi
echo "$EXISTING_HISTORY" | jq \
  --arg today "$(date -u +%Y-%m-%d)" \
  --arg failure_type "${FAILURE_TYPE}" \
  --arg error_summary "${ERROR_SUMMARY}" \
  '.[$today] = {
     warning_count: 0,
     error_count: (if $failure_type == "NONE" then 0 else 1 end),
     skipped_count: 0,
     sample_warnings: [],
     failure_type: $failure_type,
     error_summary: $error_summary
   }' > "${WARNING_HISTORY_FILE}.tmp" && mv "${WARNING_HISTORY_FILE}.tmp" "$WARNING_HISTORY_FILE"
echo "📈 Warning history updated: $WARNING_HISTORY_FILE" | tee -a "$SCRAPE_LOG"

# The same contract as scrape.sh: the summary and check steps in action.yml read these from GITHUB_ENV.
if [ -n "${GITHUB_ENV:-}" ]; then
  echo "SCRAPE_FAILURE_TYPE=${FAILURE_TYPE}" >> "$GITHUB_ENV"
  echo "SCRAPE_EXIT_CODE=${exit_code}" >> "$GITHUB_ENV"
fi

exit $exit_code

