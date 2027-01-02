#!/usr/bin/env bash
# scrape_complete <scraper repo> <commit>: is that scrape commit a complete scrape? Prints "yes <why>" or "no <why>".
# Source it (check_new_data.sh does), or run it: bash scrape_complete.sh <repo> <commit>.
#
# The rule, in this order (the scrape action writes these commits; see actions/scrape/):
# 1. A "Scrape-Complete: yes|no" trailer, when the commit has one, decides (accepted scrape yes; refused, merged
#    or auto-saved no).
# 2. Otherwise the subject:
#    - "🔄 Auto-save in-progress scrape for …" (scrape.sh, every 30 minutes while the scrape runs): no.
#    - "🧩 Merged scrape data for … after shrink" (a refused scrape merged into the last good one): no.
#    - "🔄 Auto-merge: kept scraped data" (merge_keep_scrape.sh; its first parent is the run's own commit):
#      the first parent decides.
#    - anything else, "🕷️ Scrape data for …" included: yes. Before the trailer, a night the shrink guard refused
#      also got that subject, so an old refused night reads "yes"; a new repo has none, so a first load can't be
#      misled by it.
scrape_complete() {
  local repo="$1" sha="$2" trailer subject hop
  for hop in 1 2 3 4 5 6 7 8; do
    trailer=$(git -C "$repo" log -1 --format='%(trailers:key=Scrape-Complete,valueonly,separator=%x20)' "$sha" 2>/dev/null \
      | tr -d '[:space:]' | tr '[:upper:]' '[:lower:]')
    case "$trailer" in
      yes) echo "yes trailer"; return 0 ;;
      no) echo "no trailer"; return 0 ;;
    esac
    subject=$(git -C "$repo" log -1 --format='%s' "$sha" 2>/dev/null) || { echo "no unreadable"; return 0; }
    case "$subject" in
      "🔄 Auto-save in-progress scrape"*) echo "no auto-save"; return 0 ;;
      "🧩 Merged scrape data for"*) echo "no merged-after-shrink"; return 0 ;;
      "🔄 Auto-merge: kept scraped data"*)
        sha=$(git -C "$repo" rev-parse -q --verify "${sha}^1" 2>/dev/null) || { echo "no merge-parent-missing"; return 0; }
        ;;
      *) echo "yes subject"; return 0 ;;
    esac
  done
  echo "no merges-too-deep"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  scrape_complete "$@"
fi
