#!/usr/bin/env bash
# Commit this run's formatted data and push it to the caller repo's main (action.yml's
# "Commit & push to caller repo" step; moved here from the YAML so it can be tested).
# Usage, in the caller repo's checkout: STATE=<state> FORCE_UPDATE=<true|false> commit_and_push.sh
# (SCRAPER_DATA_SHA, when set, is recorded in .windycivi/last-processed-sha.)
# Test: bash actions/format/test_commit_and_push.sh
#
# A pull that conflicts is resolved as it always was: metadata.json keeps our data plus
# extraction's _processing stamp, files/ keeps extraction's side, .windycivi/ keeps ours (but
# .windycivi/originals_too_big.jsonl keeps both sides' lines).
# Any other conflict (above all an append-only vote_event_logs.jsonl or action_logs.jsonl,
# where both sides added lines at the end) used to be committed by `git add -A` with git's
# <<<<<<< ======= >>>>>>> markers in it, and every later format run then failed reading it.
# Now such a conflict aborts the merge and fails the step: nothing is pushed, and no side is
# picked. Tonight's work is lost, but the next night runs again from the newer remote.
# And no commit or push here carries a file (outside the saved originals in */files/) with a
# line starting with a conflict marker.
set -euo pipefail
: "${STATE:?STATE is required}"
FORCE_UPDATE="${FORCE_UPDATE:-false}"

# Every git here lists paths unquoted (core.quotePath=false), so a path with a non-ASCII character is
# the same name in `git diff --name-only` as on disk and in a pathspec. Added to the config git takes
# from the environment (git 2.31+), after any entries already there.
_n="${GIT_CONFIG_COUNT:-0}"
export "GIT_CONFIG_KEY_${_n}=core.quotePath" "GIT_CONFIG_VALUE_${_n}=false" "GIT_CONFIG_COUNT=$((_n + 1))"
unset _n

# The scraper repo's clone (the action's first step) sits in the workspace; `git add -A` would stage it
# as a gitlink (as in pa-2025-2026). Every `git add -A` here leaves it out.
NOT_SCRAPER=(-- . ':!scraper-data')

# .windycivi/ keeps ours, and a path ours deleted stays deleted (format removes e.g.
# .windycivi/errors/kept_empty_fields.json when it's empty). `git checkout --ours .windycivi/` can't
# do that (the path has no "ours"), and one such path fails the checkout for every path under it,
# so those are removed first.
keep_our_deletes_in_windycivi() {
  local f
  git diff --name-only --diff-filter=U -- .windycivi/ | while IFS= read -r f; do
    if ! git rev-parse -q --verify ":2:$f" >/dev/null && git rev-parse -q --verify ":3:$f" >/dev/null; then
      git rm -q --cached -- "$f" && rm -f -- "$f"
      echo "  Kept our delete of $f"
    fi
  done
}

# .windycivi/originals_too_big.jsonl is only ever added to (actions/extract/utils/too_big.py): a conflict on it
# takes both sides' lines (actions/extract/utils/merge_list.jq), not ours, which would drop every line extract's
# side added; a line that doesn't parse is kept as it is, a conflict marker line dropped. Its errors file,
# .windycivi/errors/originals_not_kept.json, merges against the base (merge_errors.jq), so an entry one side cleared
# stays cleared. Run after `git checkout --ours .windycivi/`. A list jq can't merge anyway stays unmerged
# (guard_unresolved); an errors file that doesn't parse keeps ours, like the rest of .windycivi/.
TOO_BIG_LIST=.windycivi/originals_too_big.jsonl
TOO_BIG_ERRORS=.windycivi/errors/originals_not_kept.json
EXTRACT_UTILS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../extract/utils"
merge_too_big_list() {
  local f="$TOO_BIG_LIST" dir
  git diff --name-only --diff-filter=U -- "$f" | grep -qx "$f" || return 0
  dir="$(mktemp -d)"
  { git show ":2:$f" 2>/dev/null || true; echo; } > "$dir/ours"
  { git show ":3:$f" 2>/dev/null || true; echo; } > "$dir/theirs"
  if jq -r -n -R -f "$EXTRACT_UTILS/merge_list.jq" "$dir/ours" "$dir/theirs" > "$dir/merged"; then
    mkdir -p "$(dirname "$f")"
    mv "$dir/merged" "$f"
    git add -- "$f"
    echo "  ✓ Kept both sides' lines of $f"
  else
    echo "::error::Couldn't merge both sides' lines of $f (jq failed)"
  fi
  rm -rf "$dir"
}
merge_too_big_errors() {
  local f="$TOO_BIG_ERRORS" dir s
  git diff --name-only --diff-filter=U -- "$f" | grep -qx "$f" || return 0
  dir="$(mktemp -d)"
  for s in 1 2 3; do git show ":$s:$f" > "$dir/$s" 2>/dev/null || : > "$dir/$s"; done
  if jq -n -S --indent 2 --slurpfile b "$dir/1" --slurpfile o "$dir/2" --slurpfile t "$dir/3" \
       -f "$EXTRACT_UTILS/merge_errors.jq" > "$dir/merged" 2>/dev/null; then
    if [ "$(jq -c . "$dir/merged")" = "{}" ]; then
      git rm -q --cached -- "$f" 2>/dev/null || true
      rm -f -- "$f"
    else
      mv "$dir/merged" "$f"
      git add -- "$f"
    fi
    echo "  ✓ Merged both sides' entries of $f"
  fi  # else: ours, already on disk (git checkout --ours .windycivi/), settled as the rest of .windycivi/
  rm -rf "$dir"
}

# A line git writes for a conflict: 7 or more < or >, then a space (as in actions/scrape/merge_keep_scrape.sh).
MARKER_RE='^(<{7,}|>{7,}) '

# Paths git still holds as conflicted that the resolutions below didn't settle. `git checkout
# --ours/--theirs` writes a side to disk but leaves the path unmerged in the index, so each
# handled path counts as settled only if its file is what its resolution meant it to be.
unresolved_paths() {
  git diff --name-only --diff-filter=U | while IFS= read -r f; do
    case "$f" in
      *metadata.json*)  # ours plus extraction's stamp: settled if it parses as JSON (a marker line can't)
        jq empty "$f" >/dev/null 2>&1 && continue ;;
      "$TOO_BIG_LIST") ;;  # settled only by merge_too_big_list, which stages it: still unmerged, its jq failed
      .windycivi/*)  # ours (a path ours deleted is no longer unmerged: keep_our_deletes_in_windycivi)
        [ -f "$f" ] && [ "$(git hash-object -- "$f")" = "$(git rev-parse -q --verify ":2:$f" || true)" ] && continue ;;
      */files/*)  # extraction's (theirs)
        [ -f "$f" ] && [ "$(git hash-object -- "$f")" = "$(git rev-parse -q --verify ":3:$f" || true)" ] && continue ;;
    esac
    printf '%s\n' "$f"
  done
}

# Fail, pushing nothing: <message> <paths, one per line: an ::error:: line each>
fail_merge() {
  echo "::error::$1"
  printf '%s\n' "$2" | while IFS= read -r f; do [ -z "$f" ] || echo "::error::  $f"; done
  git merge --abort 2>/dev/null || true
  echo "❌ Nothing pushed. Tonight's work is lost; the next night runs again from the newer remote."
  exit 1
}

# Stop on a conflict the resolutions didn't settle (run after them, before `git add -A`).
guard_unresolved() {
  local left
  left="$(unresolved_paths)"
  if [ -n "$left" ]; then
    fail_merge "Unresolved conflict in $(printf '%s\n' "$left" | wc -l | tr -d ' ') file(s), with no known resolution; merge aborted, nothing committed" "$left"
  fi
}

# Files with a conflict-marker line among <names on stdin>, read from <where>: --cached (the
# next commit) or a commit. Saved originals (*/files/) are skipped: they may hold such lines.
# Exits non-zero if git grep itself fails, so a broken check can't pass as "no markers".
marker_files() {
  local where="$1" names out
  names="$(grep -Ev '(^|/)files/' | grep -v '^$' || true)"
  [ -n "$names" ] || return 0
  local args=(--cached -E "$MARKER_RE" --)
  [ "$where" = --cached ] || args=(-E "$MARKER_RE" "$where" --)
  # git grep exits 1 for no match: 0 here; an error exits 255, which stops xargs and fails the pipe.
  # -l, not -q: xargs may split the list into batches.
  out="$(printf '%s\n' "$names" | tr '\n' '\0' | \
    xargs -0 sh -c 'git --literal-pathspecs grep -I -l "$@"; r=$?; [ "$r" -le 1 ] || exit 255' marker-grep "${args[@]}")" || return 1
  [ -z "$out" ] || printf '%s\n' "$out" | sed "s|^$where:||"
}

# For an error about <paths>: which of them already had markers on origin/main before tonight's commit
# (old damage, not this run's doing: tonight only touched the file). Empty when none, or no origin/main.
old_damage_note() {
  local base before
  base="$(git rev-parse -q --verify refs/remotes/origin/main)" || return 0
  before="$(printf '%s\n' "$1" | marker_files "$base")" || return 0
  [ -z "$before" ] || echo " $(printf '%s\n' "$before" | wc -l | tr -d ' ') of them already had markers on origin/main before tonight's commit (old damage: clean it up on main): $(printf '%s\n' "$before" | tr '\n' ' ')"
}

# Before a commit: no staged file may hold a conflict-marker line. In a merge, only the files
# the merge wrote (differing from both sides) are checked: a marker file already on the
# remote isn't this run's doing, and checking it would stop every night until it's cleaned.
guard_markers_staged() {
  local names found
  if git rev-parse -q --verify MERGE_HEAD >/dev/null; then
    names="$(comm -12 <(git diff --cached --name-only --diff-filter=d HEAD | sort) \
                      <(git diff --cached --name-only --diff-filter=d MERGE_HEAD | sort))"
  else
    names="$(git diff --cached --name-only --diff-filter=d)"
  fi
  found="$(printf '%s\n' "$names" | marker_files --cached)" || fail_merge "Couldn't check the staged files for conflict markers; not committing" ""
  if [ -n "$found" ]; then
    fail_merge "Conflict markers in file(s) about to be committed; not committing.$(old_damage_note "$found")" "$found"
  fi
}

# Before a push: no file this push changes on the remote may hold a conflict-marker line.
guard_markers_pushed() {
  local base found
  base="$(git rev-parse -q --verify refs/remotes/origin/main || git rev-parse -q --verify HEAD~1 || git hash-object -t tree /dev/null)"
  found="$(git diff --name-only --diff-filter=d "$base" HEAD | marker_files HEAD)" || fail_merge "Couldn't check the files to push for conflict markers; not pushing" ""
  if [ -n "$found" ]; then
    fail_merge "Conflict markers in file(s) this push would send; not pushing.$(old_damage_note "$found")" "$found"
  fi
}

git config --local user.email "github-actions[bot]@users.noreply.github.com"
git config --local user.name "github-actions[bot]"

# Record which scraper commit we just processed so future runs can skip if unchanged
if [ -n "${SCRAPER_DATA_SHA:-}" ]; then
  mkdir -p ".windycivi"
  echo "$SCRAPER_DATA_SHA" > ".windycivi/last-processed-sha"
fi

# Commit the actual deliverables: legislative data, pipeline metadata, and DCAT catalog
# Add files only if they exist (suppress errors for missing paths)
[ -d "country:us" ] && git add country:us/ || true
[ -d ".windycivi" ] && git add .windycivi/ || true
[ -f "data.json" ] && git add data.json || true
if git diff --staged --quiet; then
  echo "No changes to commit"
else
  # Commit first (before pulling) to avoid "uncommitted changes" errors
  guard_markers_staged
  git commit -m "Automated OpenStates data update for $STATE"

  # The data repos' workflows check out main only, at depth 1 (a fresh repo's refs/govbot/files holds
  # the originals and must never be fetched). A merge works at that depth; main's history, and only
  # main's, is fetched anyway so a merge never depends on where the shallow boundary fell.
  if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
    git fetch -q --unshallow origin +refs/heads/main:refs/remotes/origin/main
  fi

  # Now pull and handle conflicts with merge strategy
  echo "📥 Pulling latest changes..."
  if ! git pull --no-rebase origin main 2>&1; then
    echo "⚠️ Merge conflict detected, resolving intelligently..."

    # Find all conflicted metadata.json files
    CONFLICTED_FILES=$(git diff --name-only --diff-filter=U | grep metadata.json || true)

    # For each conflicted metadata.json: preserve extraction's _processing object
    for file in $CONFLICTED_FILES; do
      echo "  Resolving conflict in: $file"

      # Extraction's stamp from their side: _processing is top-level in metadata.json (the old
      # `.metadata._processing` path never matched, so extraction's stamp was dropped on every conflict)
      THEIR_PROCESSING=$(git show :3:"$file" 2>/dev/null | jq -c '._processing // {} | {text_extraction_latest_update, text_extraction_from_logs_update, text_extraction_from_content_update, text_extraction_unavailable, substance_rebuild, substance_rebuild_failed} | with_entries(select(.value != null))' 2>/dev/null || echo "{}")

      # Keep our version (scraper is source of truth for bill data)
      git checkout --ours "$file"

      # Extraction's keys from their side replace ours as a whole (a cleared unavailable mark stays
      # cleared), keeping our logs_latest_update; only when their side has any
      if [ -n "$THEIR_PROCESSING" ] && [ "$THEIR_PROCESSING" != "{}" ]; then
        jq --argjson proc "$THEIR_PROCESSING" '._processing = (((._processing // {}) | del(.text_extraction_latest_update, .text_extraction_from_logs_update, .text_extraction_from_content_update, .text_extraction_unavailable, .substance_rebuild, .substance_rebuild_failed)) + $proc)' "$file" > "$file.tmp" && mv "$file.tmp" "$file"
        echo "  ✓ Preserved extraction's stamp in $file"
      fi
    done

    # Keep extraction's files/ directories (they own extracted text content). '*/files/*', not the old
    # "**/files/", which matched no path, so files/ conflicts were never resolved.
    git checkout --theirs -- '*/files/*' 2>/dev/null || true

    # Keep our .windycivi/ metadata (scraper owns pipeline metadata), our deletes included
    keep_our_deletes_in_windycivi
    git checkout --ours .windycivi/ 2>/dev/null || true
    merge_too_big_list
    merge_too_big_errors

    # Anything else still conflicted (a vote or action log both sides appended to): abort, push nothing
    guard_unresolved

    git add -A "${NOT_SCRAPER[@]}"
    guard_markers_staged
    git commit --no-edit -m "🔄 Auto-merge: kept scraper data + extraction metadata + files"
    echo "✅ Conflicts resolved intelligently"
  fi

  # Retry push up to 3 times in case of concurrent updates
  for i in 1 2 3; do
    guard_markers_pushed
    if [ "$FORCE_UPDATE" = "true" ]; then
      if git push --force-with-lease origin main; then
        echo "✅ Changes pushed successfully (attempt $i)"
        break
      fi
    else
      if git push origin main; then
        echo "✅ Changes pushed successfully (attempt $i)"
        break
      fi
    fi

    if [ $i -lt 3 ]; then
      echo "⚠️ Push failed (attempt $i), pulling and retrying..."
      # Use merge strategy for concurrent updates
      if ! git pull --no-rebase origin main 2>&1; then
        # Resolve conflicts intelligently
        CONFLICTED_FILES=$(git diff --name-only --diff-filter=U | grep metadata.json || true)
        for file in $CONFLICTED_FILES; do
          THEIR_PROCESSING=$(git show :3:"$file" 2>/dev/null | jq -c '._processing // {} | {text_extraction_latest_update, text_extraction_from_logs_update, text_extraction_from_content_update, text_extraction_unavailable, substance_rebuild, substance_rebuild_failed} | with_entries(select(.value != null))' 2>/dev/null || echo "{}")
          git checkout --ours "$file" 2>/dev/null || true
          if [ -n "$THEIR_PROCESSING" ] && [ "$THEIR_PROCESSING" != "{}" ]; then
            jq --argjson proc "$THEIR_PROCESSING" '._processing = (((._processing // {}) | del(.text_extraction_latest_update, .text_extraction_from_logs_update, .text_extraction_from_content_update, .text_extraction_unavailable, .substance_rebuild, .substance_rebuild_failed)) + $proc)' "$file" > "$file.tmp" && mv "$file.tmp" "$file"
          fi
        done
        git checkout --theirs -- '*/files/*' 2>/dev/null || true
        keep_our_deletes_in_windycivi
        git checkout --ours .windycivi/ 2>/dev/null || true
        merge_too_big_list
        merge_too_big_errors
        # Anything else still conflicted: abort, push nothing (as after the first pull)
        guard_unresolved
        git add -A "${NOT_SCRAPER[@]}" 2>/dev/null || true
        guard_markers_staged
        git commit --no-edit -m "🔄 Auto-merge: kept scraper data + extraction metadata + files" 2>/dev/null || true
      fi
      sleep 2
    else
      echo "❌ Failed to push after 3 attempts"
      exit 1
    fi
  done
fi
