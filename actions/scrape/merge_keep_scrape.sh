#!/usr/bin/env bash
# Bring origin's branch into this run's scrape commit, keeping this run's data.
# Usage, in the scraper repo after committing: merge_keep_scrape.sh <state> <branch> [exact]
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
# - exact (the final commit, whose _data is the complete scrape): _data/<state> is this run's
#   tree after any merge, clean or not, so no other copy of a bill comes along.
# - A conflict anywhere else aborts the merge and fails: nothing says which side is right.
# - Nothing holding a conflict marker is committed.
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
if git grep --cached -q -E '^(<{7,}|>{7,}) ' -- "$DATA" 2>/dev/null; then
  abort "Conflict markers in ${DATA}; not committing them"
fi
git commit -q --no-edit -m "🔄 Auto-merge: kept scraped data" || abort "git commit failed"
echo "✅ Merged origin/${BRANCH}, keeping this run's ${DATA}"
