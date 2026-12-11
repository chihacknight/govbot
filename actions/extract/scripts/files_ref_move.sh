#!/bin/bash
# The one-time move of a fresh repo's originals from its `files` branch to refs/govbot/files
# (actions/extract/docs/files-ref-move.md). Run it with bash; it needs push access to each repo.
#
#   bash files_ref_move.sh <org/repo> [<org/repo>...]
#
# Per repo, from what the server has:
#   no `files` branch               nothing to do
#   the branch, no ref              one atomic push: the ref at the branch's commit and the branch deleted, each
#                                   with a lease (the ref must not exist, the branch must still be at that commit)
#   the branch at the ref's commit, or behind it (a move stopped halfway, then extract wrote to the ref)
#                                   the branch deleted, with a lease
#   the branch with commits the ref doesn't have
#                                   nothing changed: stops, for a person to look at
# No file's bytes are downloaded or sent: only commits and folder names are fetched. A repo whose extract
# run is going or waiting is left alone. Stops at the first repo that fails; the ones before it are done.
# Running it again on a moved repo changes nothing.
set -uo pipefail

BASE=${FILES_REF_MOVE_BASE:-https://github.com/}  # tests: a local folder of bare repos (file:///…/)
REF=refs/govbot/files
OLD=refs/heads/files
[ $# -gt 0 ] || { echo "usage: bash $0 <org/repo> [<org/repo>...]" >&2; exit 2; }

move() {
  local repo=$1 url="$BASE$1.git" refs branch ref want work busy
  if [ "$BASE" = "https://github.com/" ]; then
    busy=$(gh run list -R "$repo" --workflow extract-text.yml --limit 20 --json status \
           --jq '[.[] | select(.status != "completed")] | length') \
      || { echo "$repo: couldn't ask GitHub about its extract runs; nothing changed"; return 1; }
    [ "$busy" = 0 ] || { echo "$repo: an extract run is going or waiting; nothing changed, try again after it"; return 1; }
  fi
  refs=$(git ls-remote "$url" "$REF" "$OLD") || { echo "$repo: couldn't read its refs; nothing changed"; return 1; }
  branch=$(awk -v r="$OLD" '$2 == r {print $1}' <<<"$refs")
  ref=$(awk -v r="$REF" '$2 == r {print $1}' <<<"$refs")
  if [ -z "$branch" ]; then
    echo "$repo: no files branch, nothing to move ($REF: ${ref:-none})"
    return 0
  fi
  work=$(mktemp -d)
  git init -q --bare "$work"
  if [ -z "$ref" ]; then
    want=$branch
    git -C "$work" fetch -q --depth 1 --filter=blob:none "$url" "$OLD" \
      || { echo "$repo: couldn't fetch the branch; nothing changed"; rm -rf "$work"; return 1; }
    git -C "$work" push -q --atomic "$url" --force-with-lease="$OLD:$branch" --force-with-lease="$REF:" \
        "$branch:$REF" ":$OLD" \
      || { echo "$repo: the push was refused (the branch or the ref changed meanwhile?); nothing changed"; rm -rf "$work"; return 1; }
  else
    want=$ref
    if [ "$ref" != "$branch" ]; then
      git -C "$work" fetch -q --filter=blob:none "$url" "+$REF:refs/move/ref" "+$OLD:refs/move/branch" \
        || { echo "$repo: couldn't fetch the two refs' commits; nothing changed"; rm -rf "$work"; return 1; }
      if ! git -C "$work" merge-base --is-ancestor "$branch" "$ref"; then
        echo "$repo: the files branch (${branch:0:12}) has commits $REF (${ref:0:12}) doesn't; nothing changed."
        echo "  A person has to decide which holds what (git log refs/govbot/files..refs/heads/files)."
        rm -rf "$work"; return 1
      fi
    fi
    git -C "$work" push -q --force-with-lease="$OLD:$branch" "$url" ":$OLD" \
      || { echo "$repo: deleting the branch was refused (it changed meanwhile?); nothing changed"; rm -rf "$work"; return 1; }
  fi
  rm -rf "$work"
  refs=$(git ls-remote "$url" "$REF" "$OLD") || { echo "$repo: moved, but couldn't read its refs to check"; return 1; }
  if [ "$refs" = "$want	$REF" ]; then
    echo "$repo: moved: $REF at ${want:0:12}, no files branch"
  else
    echo "$repo: after the move the server says:"; echo "$refs"; return 1
  fi
}

for repo in "$@"; do
  move "$repo" || { echo "Stopped at $repo. The repos before it are done; run it again from $repo."; exit 1; }
done
