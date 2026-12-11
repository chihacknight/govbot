#!/usr/bin/env bash
# Save govbot extract's work in a fresh repo (two-branch mode): commit main, push `files`, then push main.
#
#   save.sh --state <st> --view <the files view's git dir> [--message <text>]
#
# Run in the data repo's checkout. Used by extract's 30-minute checkpoints (utils/two_branch.py) and by the
# action's last step. Repos in the old layout (files/ on main) keep the action's own bash until they're moved.
#
# - `files` is pushed before main, every time, and main isn't pushed when `files` wasn't: main never points at
#   an original the server doesn't have (utils/files_branch.py re-applies our files on a moved `files` tip, or
#   stops naming the paths both sides wrote).
# - Originals never go on main: a staged bills/*/files/ path stops the save before the commit, and anything
#   under bills/*/files/ that main would gain from us stops it before the push.
# - main's conflicts: the scraper's metadata.json with our text_extraction_latest_update put back; ours for
#   substance.jsonl (only extract writes it) and .windycivi/; any other conflict stops the save, naming it,
#   rather than committing conflict markers.
#
# env: FORCE_UPDATE=true pushes main with --force-with-lease (the action's force-update input).
# Exit codes: 2 usage, 3 `files` not pushed (main neither), 4 an original on main, 5 a conflict it can't
# resolve, 1 anything else.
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

refuse_originals() {  # $1: what the paths are, $2: the paths
  echo "::error::Originals $1 main; they belong on the files branch. Nothing was pushed. First ones:"
  echo "$2" | head -5
  exit 4
}

resolve() {
  local f ts left
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    case "$f" in
      */metadata.json)
        ts=$(git show ":2:$f" 2>/dev/null | jq -c '._processing.text_extraction_latest_update // empty' 2>/dev/null || true)
        git checkout --theirs -- "$f"
        if [ -n "$ts" ]; then
          jq --argjson t "$ts" '._processing = ((._processing // {}) + {text_extraction_latest_update: $t})' \
            "$f" > "$f.tmp" && mv "$f.tmp" "$f"
          echo "  ✓ kept our extraction time in $f"
        fi
        git add -- "$f" ;;
      */substance.jsonl|.windycivi/*)
        git checkout --ours -- "$f"
        git add -- "$f" ;;
    esac
  done < <(git diff --name-only --diff-filter=U)
  left=$(git diff --name-only --diff-filter=U)
  if [ -n "$left" ]; then
    git merge --abort || true
    echo "::error::main has conflicts save.sh doesn't resolve; nothing was pushed to main:"
    echo "$left" | head -10
    exit 5
  fi
  git commit -q --no-edit -m "$MERGE_MESSAGE"
}

pull_main() {
  if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
    git fetch -q --unshallow origin +refs/heads/main:refs/remotes/origin/main  # main's history only
  else
    git fetch -q origin +refs/heads/main:refs/remotes/origin/main
  fi
  if ! git merge -q --no-edit -m "$MERGE_MESSAGE" origin/main; then
    echo "⚠️ main changed on the server with conflicts; resolving"
    resolve
  fi
}

# 1. Commit main (never an original).
git add country:us/
[ -d .windycivi ] && git add .windycivi/
[ -f .extraction_unavailable.json ] && git add .extraction_unavailable.json
staged=$(git diff --cached --name-only -- "$ORIGINALS")
[ -z "$staged" ] || refuse_originals "were staged for" "$staged"
if ! git diff --cached --quiet; then
  git commit -q -m "Extract text for $STATE - $(date -u +%Y-%m-%dT%H:%M:%SZ)${MESSAGE:+ ($MESSAGE)}"
fi

# 2. Push files first; main waits for it. (No view: extract stopped before opening it, so it recorded nothing
# on files and wrote no substance.jsonl.)
if [ ! -d "$VIEW" ]; then
  echo "No files view at $VIEW: nothing on the files branch to push"
elif ! python3 "$HERE/../utils/files_branch.py" push --git-dir "$VIEW"; then
  echo "::error::The files branch wasn't pushed, so main isn't either (it would point at originals the server doesn't have)."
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
