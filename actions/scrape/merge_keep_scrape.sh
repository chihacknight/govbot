#!/usr/bin/env bash
# Bring origin's branch into this run's scrape commit, keeping this run's data.
# Usage, in the scraper repo after committing: [SCRAPE_COMPLETE=yes|no] merge_keep_scrape.sh <state> <branch> [exact]
# exact only when this run replaced _data/<state> with its whole scrape (scrape.sh sets
# SCRAPE_REPLACED_DATA); otherwise a clean merge keeps what others pushed there.
#
# Something else may push to the branch during a run: a manual load or cleanup, a template
# update, or (before #86's concurrency guard, 2026-07-21) a second run. The old fallback,
# `git checkout --ours _data/<state>/ || true`, failed as a whole on rename conflicts (every
# scrape renames every file: a fresh UUID per bill), so it resolved nothing, and `git add`
# then committed git's conflict markers. OH 2026-07-21, 056c8e2 "Auto-merge: kept scraped
# data": 446 bill files holding "<<<<<<<< HEAD:_data/oh/bill_...", which the formatter has
# filed as invalid JSON ever since. And where git saw no rename, a clean merge kept both
# sides' copies of a bill under two UUIDs (OH's "duplicate-accumulated" data, cleared that day).
#
# Here:
# - A conflict inside _data/<state> resolves to this run's files, exactly (its whole tree).
# - exact (a final commit whose _data is the complete scrape): _data/<state> is this run's
#   tree after any merge, clean or not, so no other copy of a bill comes along.
# - A conflict in .windycivi/shrink_guard.json takes origin's side (see below).
# - A conflict anywhere else aborts the merge and fails: nothing says which side is right.
# - Nothing this merge produced holds a conflict marker. (Only the files that differ from
#   both sides are checked: a marker file already on either side isn't this merge's doing,
#   and checking it would stop every merge until someone removed it.)
# Exit 0: merged (or nothing to merge). Exit 1: not merged; the branch is as it was.
set -uo pipefail
STATE="$1"
BRANCH="$2"
MODE="${3:-}"
DATA="_data/${STATE}"
RUN="$(git rev-parse HEAD)"

unmerged() { git diff --name-only --diff-filter=U; }
abort() { echo "❌ $1" >&2; git merge --abort 2>/dev/null; exit 1; }

git pull --no-rebase --no-commit --no-edit origin "$BRANCH"
pulled=$?
if ! git rev-parse -q --verify MERGE_HEAD >/dev/null; then
  [ "$pulled" -eq 0 ] && exit 0  # already up to date
  echo "❌ git pull failed without a merge to resolve" >&2
  exit 1
fi

# The shrink guard's state (scrape.sh): a re-run or a queued run started before another run's push,
# so both changed it. Origin's side: the other run's base and missing counts stand, and this run's
# are dropped, which at worst counts a missing bill once less (a removal comes a night later).
GUARD=".windycivi/shrink_guard.json"
if unmerged | grep -qxF "$GUARD"; then
  git checkout --theirs -- "$GUARD" && git add -- "$GUARD" || abort "couldn't take origin's ${GUARD}"
  echo "ℹ️ ${GUARD} changed on both sides: keeping origin's"
fi

OTHER="$(unmerged | grep -v "^${DATA}/" || true)"
[ -z "$OTHER" ] || abort "Conflicts outside ${DATA}, left for a person: $(echo "$OTHER" | tr '\n' ' ' | cut -c1-500)"

if [ -n "$(unmerged)" ] || [ "$MODE" = exact ]; then
  [ -n "$(unmerged)" ] && echo "⚠️ Merge conflict in ${DATA}: keeping this run's files"
  # This run's files and only them: drop the folder from the index and disk, restore the run's.
  git rm -r -q -f --cached --ignore-unmatch -- "$DATA" >/dev/null
  rm -rf -- "$DATA"
  if git cat-file -e "${RUN}:${DATA}" 2>/dev/null; then
    git checkout "$RUN" -- "$DATA"
  fi
fi

[ -z "$(unmerged)" ] || abort "Still unresolved: $(unmerged | head -5 | tr '\n' ' ')"
# Files this merge wrote: staged content that matches neither side.
MERGED="$(comm -12 <(git diff --cached --name-only "$RUN" -- "$DATA" | sort) \
                   <(git diff --cached --name-only MERGE_HEAD -- "$DATA" | sort))"
# git grep -l, not -q: xargs may split the list, and one batch without a match would
# make the whole xargs exit non-zero.
WITH_MARKERS="$(printf '%s\n' "$MERGED" | grep -v '^$' | tr '\n' '\0' | \
  xargs -0 -r git grep --cached -l -E '^(<{7,}|>{7,}) ' -- 2>/dev/null || true)"
[ -z "$WITH_MARKERS" ] || abort "Conflict markers in files this merge wrote: $(echo "$WITH_MARKERS" | head -5 | tr '\n' ' ')"
# SCRAPE_COMPLETE (yes/no, from the caller): the trailer of the commit this merge is for, so the
# merge commit, which can end up as the branch's tip, says the same. The subject stays.
TRAILER=()
[ -z "${SCRAPE_COMPLETE:-}" ] || TRAILER=(-m "Scrape-Complete: ${SCRAPE_COMPLETE}")
git commit -q --no-edit -m "🔄 Auto-merge: kept scraped data" "${TRAILER[@]+"${TRAILER[@]}"}" || abort "git commit failed"
echo "✅ Merged origin/${BRANCH}, keeping this run's ${DATA}"
