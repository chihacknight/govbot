#!/usr/bin/env bash
# Format's "Check for new scraper data" step: is there scraped data this repo hasn't formatted yet?
#
# Env: STATE; SCRAPER_DIR (the scraper repo's clone, default scraper-data); MARKER_FILE (the data repo's
# .windycivi/last-processed-sha); FORCE_UPDATE ("true" skips the staleness check); SCRAPER_NO_DATA ("true" when
# the clone step found no _data/<st> in a repo that has never been formatted). Writes data-is-new=true|false to
# $GITHUB_OUTPUT; SCRAPER_DATA_SHA, OSDF_FIRST_SEEN, SCRAPE_KIND (complete | auto-save) and SCRAPE_COMMITTED_AT to
# $GITHUB_ENV; lines to $GITHUB_STEP_SUMMARY.
#
# A scrape commits to _data/<st>/ every 30 minutes while it runs ("🔄 Auto-save in-progress scrape", scrape.sh) and
# once when it ends ("🕷️ Scrape data for", the scrape action's final commit). The newest commit touching
# _data/<st>/ tells which: an auto-save means the scrape is still running, or ended without its final commit.
# - A repo's FIRST load (no last-processed-sha yet) is held while it would be an auto-save, and the run stays
#   green: formatting a partial scrape first would move the events watermark forward, and events older than it
#   that come in later saves would be skipped for good (io_utils.py's event gate; usa-120). fl-2025 on 2027-01-01
#   got 265 bills this way while its scrape was still running. The final commit's run formats it.
# - A later load from an auto-save goes ahead (the repo already has data; a partial night adds to it) but says so:
#   a warning, a summary line, and SCRAPE_KIND=auto-save, which commit_and_push.sh writes to
#   .windycivi/last-processed-scrape.json.
set -euo pipefail

SCRAPER_DIR="${SCRAPER_DIR:-scraper-data}"
out() { echo "$1" >> "${GITHUB_OUTPUT:-/dev/null}"; }
env_set() { echo "$1" >> "${GITHUB_ENV:-/dev/null}"; }
summary() { echo "$1" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"; }
AUTOSAVE_PREFIX="🔄 Auto-save in-progress scrape"

if [ "${SCRAPER_NO_DATA:-}" = "true" ]; then
  echo "ℹ️ No scraped data for ${STATE} yet (the clone step said so): nothing to format."
  summary "## 📊 Format Summary for ${STATE}"
  summary ""
  summary "ℹ️ **No scraped data yet**: nothing to format (this repo's first scrape hasn't written any)."
  out "data-is-new=false"
  exit 0
fi

# Get the last commit SHA that touched _data/{state}/ in the scraper repo
SCRAPER_DATA_SHA=$(git -C "$SCRAPER_DIR" log -1 --format="%H" -- "_data/${STATE}/" 2>/dev/null || echo "")

if [ -z "$SCRAPER_DATA_SHA" ]; then
  echo "⚠️ Could not determine scraper data SHA, proceeding anyway"
  out "data-is-new=true"
  exit 0
fi

echo "🔍 Scraper data SHA: ${SCRAPER_DATA_SHA:0:8}"

# When that scrape was committed: stamped as first_seen on every action
# and vote this run logs (see actions/format/utils/log_jsonl.py).
SCRAPE_COMMITTED_AT=$(git -C "$SCRAPER_DIR" log -1 --format="%cI" "$SCRAPER_DATA_SHA")
env_set "OSDF_FIRST_SEEN=${SCRAPE_COMMITTED_AT}"
echo "🕒 Scrape committed at ${SCRAPE_COMMITTED_AT}"

SUBJECT=$(git -C "$SCRAPER_DIR" log -1 --format="%s" "$SCRAPER_DATA_SHA")
case "$SUBJECT" in
  "$AUTOSAVE_PREFIX"*) SCRAPE_KIND=auto-save ;;
  *) SCRAPE_KIND=complete ;;
esac

MARKER_FILE="${MARKER_FILE:-.windycivi/last-processed-sha}"
LAST_PROCESSED_SHA=$(cat "$MARKER_FILE" 2>/dev/null || echo "")

if [ "$SCRAPE_KIND" = auto-save ] && [ -z "$LAST_PROCESSED_SHA" ]; then
  if [ "${FORCE_UPDATE:-}" = "true" ]; then
    echo "::warning title=Partial first load::Forced: this repo's first load is an in-progress scrape (auto-save ${SCRAPER_DATA_SHA:0:7}); events dated before its newest won't be taken from later saves."
  else
    echo "ℹ️ First load held: scrape still running (auto-save ${SCRAPER_DATA_SHA:0:7})"
    summary "## 📊 Format Summary for ${STATE}"
    summary ""
    summary "ℹ️ **First load held**: scrape still running (auto-save \`${SCRAPER_DATA_SHA:0:7}\`). The scrape's final commit is formatted in full."
    out "data-is-new=false"
    exit 0
  fi
fi

new_data() {
  env_set "SCRAPER_DATA_SHA=${SCRAPER_DATA_SHA}"
  env_set "SCRAPE_KIND=${SCRAPE_KIND}"
  env_set "SCRAPE_COMMITTED_AT=${SCRAPE_COMMITTED_AT}"
  if [ "$SCRAPE_KIND" = auto-save ]; then
    echo "::warning title=Partial scrape::Formatting an in-progress scrape (auto-save ${SCRAPER_DATA_SHA:0:7} at ${SCRAPE_COMMITTED_AT}): tonight adds only what it had saved so far."
    summary "⚠️ **Partial scrape**: formatted auto-save \`${SCRAPER_DATA_SHA:0:7}\` (${SCRAPE_COMMITTED_AT}), not a finished scrape."
  fi
  out "data-is-new=true"
}

# Force update bypasses the staleness check
if [ "${FORCE_UPDATE:-}" = "true" ]; then
  echo "⚡ Force update — skipping staleness check"
  new_data
  exit 0
fi

if [ -n "$LAST_PROCESSED_SHA" ] && [ "$SCRAPER_DATA_SHA" = "$LAST_PROCESSED_SHA" ]; then
  echo "ℹ️ Scraper data unchanged (${SCRAPER_DATA_SHA:0:8}) — nothing to format"
  summary "## 📊 Format Summary for ${STATE}"
  summary ""
  summary "ℹ️ **No new scraper data** — skipped (SHA unchanged)."
  out "data-is-new=false"
else
  echo "✅ New scraper data (${SCRAPER_DATA_SHA:0:8})"
  new_data
fi
