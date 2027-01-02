#!/usr/bin/env bash
# Format's "Check for new scraper data" step: is there scraped data this repo hasn't formatted yet?
#
# Env: STATE; SCRAPER_DIR (the scraper repo's clone, default scraper-data); MARKER_FILE (the data repo's
# .windycivi/last-processed-sha); FORCE_UPDATE ("true" skips the staleness check); SCRAPER_NO_DATA ("true" when
# the clone step found no _data/<st> in a repo that has never been formatted). Writes data-is-new=true|false to
# $GITHUB_OUTPUT; SCRAPER_DATA_SHA, OSDF_FIRST_SEEN, SCRAPE_KIND (complete | partial), SCRAPE_WHY and
# SCRAPE_COMMITTED_AT to $GITHUB_ENV; lines to $GITHUB_STEP_SUMMARY.
#
# The newest commit touching _data/<st>/ is a complete scrape or not by scrape_complete.sh's rule (a
# Scrape-Complete trailer, else its subject: an auto-save, "🔄 Auto-save in-progress scrape", means the scrape is
# still running or ended without its final commit).
# - A repo's FIRST load (no last-processed-sha yet, marker.sh) is held while that commit isn't complete, and the
#   run stays green with a notice: formatting a partial scrape first would move the events watermark forward, and
#   events older than it that come in later saves would be skipped for good (io_utils.py's event gate; usa-120).
#   fl-2025 on 2027-01-01 got 265 bills this way while its scrape was still running. The complete scrape's run
#   formats it.
# - The hold lasts at most HOLD_HOURS (48: the longest scrape timeout is Ida's 42 h), counted from the oldest of
#   the incomplete _data commits since the last complete one. After that the run goes RED and loads nothing: the
#   scrape ended without its final commit (it failed or timed out after its auto-saves), or every night since the
#   last complete one was refused. The wait adds up across scrape runs, so a retry still running can be past 48 h
#   too: the message says to check the scraper repo's runs. The red is a failed format run in Actions; the
#   auditor doesn't see it yet (it files a never-formatted repo as "no record"; Jurisdictions' auditor PR).
# - A later load that isn't complete goes ahead (the repo already has data; a partial night adds to it) but says
#   so: a warning, a summary line, and SCRAPE_KIND=partial, which commit_and_push.sh writes to
#   .windycivi/last-processed-scrape.json.
set -euo pipefail

SCRAPER_DIR="${SCRAPER_DIR:-scraper-data}"
out() { echo "$1" >> "${GITHUB_OUTPUT:-/dev/null}"; }
env_set() { echo "$1" >> "${GITHUB_ENV:-/dev/null}"; }
summary() { echo "$1" >> "${GITHUB_STEP_SUMMARY:-/dev/null}"; }
# shellcheck source=scrape_complete.sh
source "$(dirname "${BASH_SOURCE[0]}")/scrape_complete.sh"
# shellcheck source=marker.sh
source "$(dirname "${BASH_SOURCE[0]}")/marker.sh"
HOLD_HOURS=48
NOW="${NOW_EPOCH:-$(date +%s)}"  # tests and the replay set NOW_EPOCH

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

# at_edge <commit>: is it at the clone's shallow edge (in .git/shallow)? git shows an edge commit as adding its
# whole tree, so `git log -- _data/<st>` lists it whether or not it touched _data.
at_edge() {
  case "$(cat "$(git -C "$SCRAPER_DIR" rev-parse --absolute-git-dir 2>/dev/null)/shallow" 2>/dev/null)" in
    *"$1"*) return 0 ;;
  esac
  return 1
}

# The newest commit touching _data/<st>/ is the edge commit: none of the cloned commits may have touched it (20
# refused nights that change only .windycivi/, vi-36's quiet nights). Fetch 200 more commits and look again; still
# the edge (a repo quiet for 220+ commits, which is small), fetch the whole history once. If a fetch fails we can't
# tell which scrape this data is from: treated as partial below (shallow-edge).
# Every fetch here is --filter=blob:none (the clone becomes a partial clone): these looks need only commits and
# trees, and the data was copied out of the clone in the clone step, so no old blob is ever read (a quiet
# usa-119-scraper's whole history is ~3.6 GB of blobs).
EDGE=no
data_sha() { git -C "$SCRAPER_DIR" log -1 --format="%H" -- "_data/${STATE}/" 2>/dev/null || echo "$SCRAPER_DATA_SHA"; }
if at_edge "$SCRAPER_DATA_SHA"; then
  echo "🔍 ${SCRAPER_DATA_SHA:0:8} is at the clone's shallow edge: fetching 200 more commits to find the last one that touched _data/${STATE}/"
  if git -C "$SCRAPER_DIR" fetch -q --filter=blob:none --deepen=200 origin 2>/dev/null; then
    SCRAPER_DATA_SHA=$(data_sha)
    if at_edge "$SCRAPER_DATA_SHA"; then
      echo "🔍 Still at the edge after 200 more: fetching the whole history"
      if git -C "$SCRAPER_DIR" fetch -q --filter=blob:none --unshallow origin 2>/dev/null; then
        SCRAPER_DATA_SHA=$(data_sha)
      else
        echo "⚠️ Couldn't fetch the whole scraper history"
      fi
    fi
  else
    echo "⚠️ Couldn't fetch more scraper history"
  fi
  if at_edge "$SCRAPER_DATA_SHA"; then
    EDGE=yes
    echo "⚠️ Still at the shallow edge: can't tell which scrape ${SCRAPER_DATA_SHA:0:8} is from, so it's treated as partial"
  fi
fi

echo "🔍 Scraper data SHA: ${SCRAPER_DATA_SHA:0:8}"

# When that scrape was committed: stamped as first_seen on every action
# and vote this run logs (see actions/format/utils/log_jsonl.py).
SCRAPE_COMMITTED_AT=$(git -C "$SCRAPER_DIR" log -1 --format="%cI" "$SCRAPER_DATA_SHA")
env_set "OSDF_FIRST_SEEN=${SCRAPE_COMMITTED_AT}"
echo "🕒 Scrape committed at ${SCRAPE_COMMITTED_AT}"

read -r COMPLETE SCRAPE_WHY <<< "$(scrape_complete_data "$SCRAPER_DIR" "$SCRAPER_DATA_SHA")"
if [ "$EDGE" = yes ]; then COMPLETE=no; SCRAPE_WHY=shallow-edge; fi
if [ "$COMPLETE" = yes ]; then SCRAPE_KIND=complete; else SCRAPE_KIND=partial; fi
WHAT="${SCRAPE_WHY} ${SCRAPER_DATA_SHA:0:7}"  # how the run names it, e.g. "auto-save abc1234"

MARKER_FILE="${MARKER_FILE:-.windycivi/last-processed-sha}"
LAST_PROCESSED_SHA=$(marker_sha "$MARKER_FILE")

# waiting_since: since when this repo has been waiting for a complete scrape. WAIT_SHA = the oldest _data/<st>
# commit in the run of incomplete ones that ends at the newest; WAIT_FROM = its commit time (epoch).
# - A commit at the clone's shallow edge shows in `git log -- _data` whether it touched _data or not, so it is no
#   proof of a complete scrape: an incomplete one there still counts, a "complete" one ends the look unproved.
# - If the look ends at the edge within HOLD_HOURS (--depth 20 is ~10 h of 30-minute auto-saves), fetch the last
#   HOLD_HOURS + 2 h and look again, once. If that fetch fails (and always without a remote: tests, the replay) it
#   measures what the clone holds, which can under-count the wait; a failed fetch says so.
# - Each commit is judged by scrape_complete alone, not by scrape_complete_data's later-commit "yes". Today that
#   changes nothing (no trailers yet). Once trailers exist, a complete scrape whose final commit changed nothing in
#   _data doesn't end the run of incomplete commits here, so the wait can be overstated, and go red early.
waiting_since() {
  local c pass edge
  for pass in 1 2; do
    WAIT_SHA="$SCRAPER_DATA_SHA"; edge=no
    for c in $(git -C "$SCRAPER_DIR" log --format=%H -- "_data/${STATE}/" 2>/dev/null); do
      case "$(scrape_complete "$SCRAPER_DIR" "$c")" in
        yes*) if at_edge "$c"; then edge=yes; fi; break ;;
      esac
      WAIT_SHA="$c"
      if at_edge "$c"; then edge=yes; break; fi
    done
    WAIT_FROM=$(git -C "$SCRAPER_DIR" log -1 --format=%ct "$WAIT_SHA")
    if [ "$edge" = no ] || [ "$pass" = 2 ] || [ $(( NOW - WAIT_FROM )) -ge $(( HOLD_HOURS * 3600 )) ]; then
      return 0
    fi
    echo "🔍 Fetching the last $(( HOLD_HOURS + 2 )) h of scraper history, to see how long the first load has waited"
    if ! git -C "$SCRAPER_DIR" fetch -q --filter=blob:none --shallow-since="$(( HOLD_HOURS + 2 )) hours ago" origin 2>/dev/null; then
      echo "⚠️ Couldn't fetch older scraper history: the wait below counts only what the clone holds, and may be under-counted"
      return 0
    fi
  done
}

if [ "$SCRAPE_KIND" = partial ] && [ -z "$LAST_PROCESSED_SHA" ]; then
  if [ "${FORCE_UPDATE:-}" = "true" ]; then
    echo "::warning title=Partial first load::Forced: this repo's first load is not a complete scrape (${WHAT}); events dated before its newest won't be taken from later saves."
  else
    waiting_since
    AGE_S=$(( NOW - WAIT_FROM ))
    AGE="$(( AGE_S / 3600 )) h"
    summary "## 📊 Format Summary for ${STATE}"
    summary ""
    if [ "$AGE_S" -ge $(( HOLD_HOURS * 3600 )) ]; then
      if [ "$SCRAPE_WHY" = shallow-edge ]; then
        # A scrape won't help here: the data may be complete, the history to tell was unreachable.
        ADVICE="the scraper history couldn't be fetched to tell which scrape this data is from; rerun this format, or run it with force-update to load it as it is."
      else
        ADVICE="check the scraper repo's runs; start one if none is running."
      fi
      # The title "First load waiting" is matched exactly by the state-auditor (#731): change it only with them.
      echo "::error title=First load waiting::First load waiting more than ${HOLD_HOURS} h for a complete scrape (${WHAT}, waiting ${AGE}). Nothing loaded: ${ADVICE}"
      summary "❌ **First load waiting more than ${HOLD_HOURS} h** for a complete scrape (\`${WHAT}\`, waiting ${AGE}). Nothing loaded: ${ADVICE}"
      out "data-is-new=false"
      exit 1
    fi
    if [ "$SCRAPE_WHY" = auto-save ]; then
      echo "::notice title=First load held::First load held: the scrape is still running, or it ended without its final commit (${WHAT}, waiting ${AGE})"
    else
      echo "::notice title=First load held::First load held: the newest scrape isn't complete (${WHAT}, waiting ${AGE})"
    fi
    summary "ℹ️ **First load held**: the newest scrape isn't complete (\`${WHAT}\`, waiting ${AGE}; red after ${HOLD_HOURS} h). A complete scrape is formatted in full."
    out "data-is-new=false"
    exit 0
  fi
fi

new_data() {
  env_set "SCRAPER_DATA_SHA=${SCRAPER_DATA_SHA}"
  env_set "SCRAPE_KIND=${SCRAPE_KIND}"
  env_set "SCRAPE_WHY=${SCRAPE_WHY}"
  env_set "SCRAPE_COMMITTED_AT=${SCRAPE_COMMITTED_AT}"
  if [ "$SCRAPE_KIND" = partial ]; then
    echo "::warning title=Partial scrape::Formatting a scrape that isn't complete (${WHAT}, committed ${SCRAPE_COMMITTED_AT}): tonight adds only what it holds."
    summary "⚠️ **Partial scrape**: formatted \`${WHAT}\` (${SCRAPE_COMMITTED_AT}), not a complete scrape."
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
