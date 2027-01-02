#!/usr/bin/env bash
# no_scraper_data.sh <marker file> <what is missing>: the clone step found no scraped data for this state.
# - A repo never formatted (marker.sh) is a new pair before its first scrape wrote anything (usa-120 before
#   GovInfo lists the 120th): an ℹ️ line, SCRAPER_NO_DATA=true to $GITHUB_ENV, exit 0 (green, nothing to format).
# - A repo that has been formatted: "❌ <what is missing>", exit 1 (the step goes red, as before).
set -euo pipefail
# shellcheck source=marker.sh
source "$(dirname "${BASH_SOURCE[0]}")/marker.sh"
if never_formatted "$1"; then
  echo "ℹ️ $2 yet, and this repo has never been formatted: nothing to format."
  echo "SCRAPER_NO_DATA=true" >> "${GITHUB_ENV:-/dev/null}"
  exit 0
fi
echo "❌ $2"
exit 1
