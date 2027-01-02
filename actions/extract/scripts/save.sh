#!/usr/bin/env bash
# Save govbot extract's work in a fresh repo (two-branch mode): commit main, push `files`, then push main.
#
#   save.sh --state <st> --view <the files view's git dir> [--message <text>]
#
# Run in the data repo's checkout. Used by extract's 30-minute checkpoints (utils/two_branch.py) and by the
# action's last step. A repo in the old layout (files/ on main) is refused by the action's layout step.
#
# - `files` is pushed before main, every time, and main isn't pushed when `files` wasn't: main never points at
#   an original the server doesn't have (utils/files_branch.py re-applies our files on a moved `files` tip, or
#   stops naming the paths both sides wrote).
# - A bill's extraction stamp is saved only with its substance.jsonl: stamps a flush made and didn't finish
#   (listed in the view's extract-unbuilt.txt, e.g. a run killed outright) are put back first.
# - Originals never go on main: a staged bills/*/files/ path stops the save before the commit, and anything
#   under bills/*/files/ that main would gain from us stops it before the push.
# - main's conflicts: the scraper's metadata.json with extract's keys put back (text_extraction_latest_update,
#   text_extraction_from_logs_update, text_extraction_from_content_update, text_extraction_unavailable and
#   substance_rebuild and substance_rebuild_failed,
#   top-level _processing); ours for
#   substance.jsonl and .windycivi/, but both sides' lines for .windycivi/originals_too_big.jsonl (only ever added
#   to: utils/merge_list.jq) and both sides' entries for .windycivi/errors/originals_not_kept.json (utils/
#   merge_errors.jq); .extraction_unavailable.json rebuilt from the merged marks (it's rebuilt after
#   every merge, conflict or not). Any other conflict, including a file deleted on one side (a bill removed
#   from main while extract ran) or a metadata.json extract's stamp can't be put back in (jq fails: the server's
#   file doesn't parse or is empty), stops the save with the merge aborted: a merge is never left open, and an
#   open one is never committed. A merge this script started and couldn't end (killed) is marked in .git, and
#   the next save aborts it; any other open merge stops the save.
#
# env: FORCE_UPDATE=true pushes main with --force-with-lease (the action's force-update input).
# Exit codes: 2 usage, 3 `files` not pushed (main neither), 4 an original on main, 5 main can't be merged (a
# conflict it doesn't resolve, histories that don't join, or a merge already open), 1 anything else.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
STATE="" VIEW="" MESSAGE=""
while [ $# -gt 0 ]; do
  case "$1" in
    --state) STATE="$2"; shift 2 ;;
    --view) VIEW="$2"; shift 2 ;;
    --message) MESSAGE="$2"; shift 2 ;;
    *) echo "::error::save.sh: unknown argument $1"; exit 2 ;;
  esac
done
if [ -z "$STATE" ] || [ -z "$VIEW" ]; then
  echo "::error::save.sh needs --state and --view"
  exit 2
fi

ORIGINALS=':(glob)country:us/**/bills/*/files/**'
MERGE_MESSAGE="🔄 Auto-merge: kept scraper data + extraction metadata + substance"
EXTRACT_KEYS='{text_extraction_latest_update, text_extraction_from_logs_update, text_extraction_from_content_update, text_extraction_unavailable, substance_rebuild, substance_rebuild_failed}'

MARK="$(git rev-parse --git-dir)/govbot-save-merge"  # the commit a merge save.sh started was merging in
JQ_OUT="$(git rev-parse --git-dir)/govbot-save-metadata.json"  # resolve's jq writes here, outside the tree
if git rev-parse -q --verify MERGE_HEAD >/dev/null; then
  if [ -f "$MARK" ] && [ "$(cat "$MARK")" = "$(git rev-parse MERGE_HEAD)" ] &&
     [ "$(head -1 "$(git rev-parse --git-dir)/MERGE_MSG" 2>/dev/null)" = "$MERGE_MESSAGE" ]; then
    echo "⚠️ An earlier save's merge was left open (that save was killed); aborting it"
    git merge --abort
  else
    echo "::error::A merge is already open in the checkout; save.sh never commits one it didn't resolve. Nothing was saved."
    exit 5
  fi
fi
rm -f "$MARK"
# From here on, a merge this script starts is aborted on any failure, a cancelled run's SIGTERM included.
trap 'rc=$?; if [ $rc -ne 0 ] && git rev-parse -q --verify MERGE_HEAD >/dev/null; then git merge --abort || true; fi; rm -f "$MARK"' EXIT
trap 'exit 143' TERM
trap 'exit 130' INT

refuse_originals() {  # $1: what the paths are, $2: the paths
  echo "::error::Originals $1 main; they belong in refs/govbot/files. Nothing was pushed. First ones:"
  echo "$2" | head -5
  exit 4
}

unresolved() {  # $1: why
  git merge --abort || true
  echo "::error::main can't be merged ($1); nothing was pushed to main. The next run starts from the server's main."
  exit 5
}

# The unavailable list, rebuilt from the marks in the tree and staged (a removal too, when no bill is marked). Run
# before the first commit and after every merge with the server's main, so the pushed list matches the pushed
# marks. A list that can't be rebuilt doesn't stop the save.
LIST=.extraction_unavailable.json
relist() {
  python3 "$HERE/../utils/unavailable_list.py" . || echo "::warning::couldn't rebuild $LIST"
  if [ -f "$LIST" ] || git ls-files --error-unmatch "$LIST" >/dev/null 2>&1; then
    git add -A -- "$LIST"
  fi
}

# .windycivi/originals_too_big.jsonl, conflicted: the union of both sides' lines (utils/merge_list.jq; a side
# that deleted it adds none; a line that doesn't parse is kept as it is, a conflict marker line dropped). Written in
# .git first, so no half-written file is staged; a jq that fails anyway stops the save. "Ours" would drop every line
# the server's side added (another run's files over the limit).
# .windycivi/errors/originals_not_kept.json, conflicted (or deleted on one side: it goes when empty): merged against
# the base (utils/merge_errors.jq), so an entry one side cleared (its copy kept) stays cleared. A side that doesn't
# parse: ours, as for the rest of .windycivi/ (an error list, written again by the next failure).
TOO_BIG_LIST=.windycivi/originals_too_big.jsonl
TOO_BIG_ERRORS=.windycivi/errors/originals_not_kept.json
merge_too_big_list() {
  local f="$1"
  { git show ":2:$f" 2>/dev/null || true; echo; } > "$JQ_OUT.ours"
  { git show ":3:$f" 2>/dev/null || true; echo; } > "$JQ_OUT.theirs"
  if ! jq -r -n -R -f "$HERE/../utils/merge_list.jq" "$JQ_OUT.ours" "$JQ_OUT.theirs" > "$JQ_OUT"; then
    rm -f "$JQ_OUT" "$JQ_OUT.ours" "$JQ_OUT.theirs"
    unresolved "couldn't merge both sides of $f: jq failed"
  fi
  rm -f "$JQ_OUT.ours" "$JQ_OUT.theirs"
  mv "$JQ_OUT" "$f"
  git add -- "$f"
  echo "  ✓ kept both sides' lines of $f"
}
merge_too_big_errors() {
  local f="$1" s
  for s in 1 2 3; do git show ":$s:$f" > "$JQ_OUT.$s" 2>/dev/null || : > "$JQ_OUT.$s"; done
  if jq -n -S --indent 2 --slurpfile b "$JQ_OUT.1" --slurpfile o "$JQ_OUT.2" --slurpfile t "$JQ_OUT.3" \
       -f "$HERE/../utils/merge_errors.jq" > "$JQ_OUT" 2>/dev/null; then
    if [ "$(jq -c . "$JQ_OUT")" = "{}" ]; then
      git rm -q --cached -- "$f" 2>/dev/null || true
      rm -f -- "$f"
    else
      mkdir -p "$(dirname "$f")"
      mv "$JQ_OUT" "$f"
      git add -- "$f"
    fi
    echo "  ✓ merged both sides' entries of $f"
  elif [ -s "$JQ_OUT.2" ]; then
    git checkout --ours -- "$f"
    git add -- "$f"
  else
    git rm -q --cached -- "$f" 2>/dev/null || true
    rm -f -- "$f"
  fi
  rm -f "$JQ_OUT" "$JQ_OUT.1" "$JQ_OUT.2" "$JQ_OUT.3"
}

resolve() {
  local f stages ours left="" list=""
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    if [ "$f" = "$LIST" ]; then list=1; continue; fi  # rebuilt below, once the marks are resolved
    if [ "$f" = "$TOO_BIG_LIST" ]; then merge_too_big_list "$f"; continue; fi
    if [ "$f" = "$TOO_BIG_ERRORS" ]; then merge_too_big_errors "$f"; continue; fi
    stages=$(git ls-files -u -- "$f" | awk '{print $3}' | sort -u | tr -d '\n')
    case "$stages" in
      *2*3*) ;;
      *) left="$left$f (deleted on one side)"$'\n'; continue ;;
    esac
    case "$f" in
      */metadata.json)
        # -e: jq exits non-zero when it prints nothing (an empty file), not only when the JSON doesn't parse
        ours=$(git show ":2:$f" | jq -e -c "._processing // {} | $EXTRACT_KEYS | with_entries(select(.value != null))") ||
          unresolved "couldn't read extract's stamp from our $f: jq failed"
        git checkout --theirs -- "$f"
        if [ "$ours" != "{}" ]; then  # extract's keys are ours as a whole: one we removed stays removed
          # A jq that fails (the server's file doesn't parse, or is empty: -e) stops the save: the stamp is never
          # lost silently. Its output goes in .git, never in the tree, so no half-written file can be staged.
          if ! jq -e --argjson ours "$ours" '._processing = (((._processing // {}) | del(.text_extraction_latest_update, .text_extraction_from_logs_update, .text_extraction_from_content_update, .text_extraction_unavailable, .substance_rebuild, .substance_rebuild_failed)) + $ours)' "$f" > "$JQ_OUT"; then
            rm -f "$JQ_OUT"
            unresolved "couldn't put extract's stamp back in $f: jq failed"
          fi
          mv "$JQ_OUT" "$f"
          echo "  ✓ kept extract's stamp in $f"
        fi
        git add -- "$f" ;;
      */substance.jsonl|.windycivi/*)
        git checkout --ours -- "$f"
        git add -- "$f" ;;
      *) left="$left$f"$'\n' ;;
    esac
  done < <(git diff --name-only --diff-filter=U)
  if [ -n "$left" ]; then
    echo "Conflicts save.sh doesn't resolve:"
    printf '%s' "$left" | head -10
    case "$left" in
      *"(deleted on one side)"*)
        echo "::warning::A bill was deleted on main while extract had it. Every save of main in this run stops here"
        echo "  too (refs/govbot/files is still pushed); the next run starts from main without that bill and does"
        echo "  this run's other bills again." ;;
    esac
    unresolved "conflicts"
  fi
  if [ -n "$list" ]; then
    # One valid side first (in a modify/delete the worktree already holds it): a rebuild that fails then leaves
    # a stale list, never one with conflict markers.
    git checkout -q --theirs -- "$LIST" 2>/dev/null || true
    relist
  fi
  git commit -q --no-edit -m "$MERGE_MESSAGE"
  rm -f "$MARK"
}

pull_main() {
  # The checkout is main only, at depth 1. A merge works at that depth; main's history (small on a fresh repo,
  # main only, never `files`) is fetched anyway so a merge never depends on where the shallow boundary fell.
  if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
    git fetch -q --unshallow origin +refs/heads/main:refs/remotes/origin/main
  else
    git fetch -q origin +refs/heads/main:refs/remotes/origin/main
  fi
  git rev-parse origin/main > "$MARK"
  if git merge -q --no-edit -m "$MERGE_MESSAGE" origin/main; then
    rm -f "$MARK"
  else
    if [ -z "$(git diff --name-only --diff-filter=U)" ]; then
      unresolved "the server's main and this run's don't merge, though nothing conflicts: was main rewritten?"
    fi
    echo "⚠️ main changed on the server with conflicts; resolving"
    resolve
  fi
  # The merge can remove a marked bill or bring a mark: the list follows the merged marks.
  relist
  if ! git diff --cached --quiet -- "$LIST"; then
    git commit -q -m "Extract: rebuild $LIST after merging main"
  fi
}

# 0. Stamps a flush made and didn't finish go back to what main has: their bills' substance wasn't written.
if [ -f "$VIEW/extract-unbuilt.txt" ]; then
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    if git checkout HEAD -- "$f" 2>/dev/null; then
      echo "  ↩ put back $f (its bill's substance.jsonl wasn't built)"
    else
      echo "::warning::couldn't put back $f (not on main?): its bill's substance.jsonl wasn't built"
    fi
  done < "$VIEW/extract-unbuilt.txt"
  rm -f "$VIEW/extract-unbuilt.txt"
fi

# 1. Commit main (never an original). The unavailable list is rebuilt from the marks as they'll be committed
# (after step 0), so it's right on every outcome; a list that can't be rebuilt doesn't stop the save.
relist
git add country:us/
[ -d .windycivi ] && git add .windycivi/
staged=$(git diff --cached --name-only -- "$ORIGINALS")
[ -z "$staged" ] || refuse_originals "were staged for" "$staged"
if ! git diff --cached --quiet; then
  git commit -q -m "Extract text for $STATE - $(date -u +%Y-%m-%dT%H:%M:%SZ)${MESSAGE:+ ($MESSAGE)}"
fi

# 2. Push files first; main waits for it. (No view: extract stopped before opening it, so it recorded nothing
# on files and wrote no substance.jsonl.)
if [ ! -d "$VIEW" ]; then
  echo "No files view at $VIEW: nothing for refs/govbot/files to push"
elif ! python3 "$HERE/../utils/files_branch.py" push --git-dir "$VIEW"; then
  echo "::error::refs/govbot/files wasn't pushed, so main isn't either (it would point at originals the server doesn't have)."
  exit 3
fi

# 3. Push main.
git fetch -q origin +refs/heads/main:refs/remotes/origin/main
if [ "$(git rev-list --count origin/main..HEAD)" = "0" ]; then
  echo "No changes to main"
  exit 0
fi
for i in 1 2 3; do
  pull_main
  gained=$(git diff --name-only --diff-filter=AM origin/main HEAD -- "$ORIGINALS")
  [ -z "$gained" ] || refuse_originals "would be added to" "$gained"
  if [ "${FORCE_UPDATE:-false}" = "true" ]; then
    git push -q --force-with-lease origin HEAD:main && { echo "✅ main pushed (attempt $i)"; exit 0; }
  else
    git push -q origin HEAD:main && { echo "✅ main pushed (attempt $i)"; exit 0; }
  fi
  echo "⚠️ pushing main failed (attempt $i)"
  sleep 2
done
echo "::error::pushing main failed 3 times"
exit 1
