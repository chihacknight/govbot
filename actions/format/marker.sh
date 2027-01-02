#!/usr/bin/env bash
# The data repo's "has this repo been formatted?" marker: .windycivi/last-processed-sha, written by
# commit_and_push.sh after every load. Source it (check_new_data.sh and no_scraper_data.sh do).
#
# marker_sha <file>: the sha it holds, whitespace stripped; empty when the file is missing or holds no sha.
# never_formatted <file>: true when it holds no sha. That is about the marker, not about bills: a repo seeded by
#   `jurisdictions.py seed` has bills but no marker, so it counts as never formatted (its first load is held like a
#   new pair's, and no scraper data is green, not red).
marker_sha() { { tr -d '[:space:]' < "$1"; } 2>/dev/null || true; }
never_formatted() { [ -z "$(marker_sha "$1")" ]; }
