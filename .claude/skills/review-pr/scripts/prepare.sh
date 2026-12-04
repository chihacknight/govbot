#!/usr/bin/env bash
# Check out a pull request for a local review and pick its reviewers.
# Usage: prepare.sh <pr-number>   (run from anywhere inside a govbot clone)
# Prints KEY=VALUE lines: PR, TITLE, AUTHOR, STATE, HEAD_SHA, BASE, MERGE_BASE, WORKTREE, OUT_DIR,
# RUN_CODE (yes only when the author has write or admin access), REVIEWERS, ALREADY_REVIEWED.
# Writes the reviewers' inputs to OUT_DIR: diff.patch, changed.txt, pr.md. Nothing is posted.
set -euo pipefail

pr="${1:?usage: prepare.sh <pr-number>}"
[[ "$pr" =~ ^[0-9]+$ ]] || { echo "not a PR number: $pr" >&2; exit 2; }

nwo="chihacknight/govbot"   # reviews are of this repo's PRs, even from a fork's clone
repo_root="$(git rev-parse --show-toplevel)"
common="$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir)"
home_dir="${GOVBOT_REVIEW_DIR:-$HOME/.govbot/reviews}"

json="$(gh pr view "$pr" --repo "$nwo" --json title,author,headRefOid,baseRefName,state,body)"
title="$(jq -r '.title | gsub("[\r\n]"; " ")' <<<"$json")"   # one line: it goes into KEY=VALUE output
author="$(jq -r .author.login <<<"$json")"
state="$(jq -r .state <<<"$json")"
head="$(jq -r .headRefOid <<<"$json")"
base="$(jq -r .baseRefName <<<"$json")"

# "+": PR heads are force-pushed after rebases; without it git refuses the update.
url="https://github.com/$nwo.git"
git --git-dir="$common" fetch -q "$url" "+refs/heads/$base:refs/review/base-$pr" "+pull/$pr/head:refs/review/pr-$pr" \
  || { echo "fetch of PR #$pr or its base '$base' failed" >&2; exit 1; }
[ "$(git --git-dir="$common" rev-parse "refs/review/pr-$pr")" = "$head" ] || { echo "fetched head does not match $head; the PR moved, retry" >&2; exit 1; }
merge_base="$(git --git-dir="$common" merge-base "refs/review/base-$pr" "$head")"

# Running a PR's code (tests, builds) here is only safe for people who could push it to main anyway.
perm="$(gh api "repos/$nwo/collaborators/$author/permission" -q .permission 2>/dev/null || echo none)"
run_code=no
case "$perm" in admin|write|maintain) run_code=yes ;; esac

wt="$home_dir/worktrees/pr-$pr"
if [ "$run_code" = no ]; then
  # Untrusted author: a fresh checkout with symlinks written as plain files, so a link in the PR
  # (say docs/x -> ~/.ssh) cannot point the read-only reviewers outside the worktree.
  [ -d "$wt" ] && git --git-dir="$common" worktree remove --force "$wt"
  mkdir -p "$home_dir/worktrees"
  # -c on each command, never `git config`: that would write the repo config every worktree shares.
  git --git-dir="$common" worktree add -q --no-checkout --detach "$wt" "$head"
  git -C "$wt" -c core.symlinks=false checkout -q -f --detach "$head"
elif [ -d "$wt" ]; then
  # A previous review may have changed tracked files (lockfiles, snapshots): start from the exact head.
  git -C "$wt" checkout -q -f --detach "$head"
  git -C "$wt" reset -q --hard "$head"
  git -C "$wt" clean -qfdx -e node_modules -e target
else
  mkdir -p "$home_dir/worktrees"
  git --git-dir="$common" worktree add -q --detach "$wt" "$head"
fi

out="$home_dir/pr-$pr/${head:0:7}"
already=no; [ -f "$out/review.md" ] && already=yes
mkdir -p "$out"


# --no-renames: a file moved out of docs/ or schemas/ still counts for those areas.
git -C "$wt" diff --no-renames "$merge_base" "$head" > "$out/diff.patch"
git -C "$wt" diff --no-renames --name-only "$merge_base" "$head" > "$out/changed.txt"
jq -r '"# #'"$pr"': \(.title)\n\nAuthor: \(.author.login)\n\n\(.body)"' <<<"$json" > "$out/pr.md"

changed="$(cat "$out/changed.txt")"
reviewers="review-correctness review-security review-simplicity"
grep -qE '^(actions/|schemas/|scripts/|catalog\.json$|llms\.txt$|.*jurisdictions.*\.ya?ml$|\.github/workflows/)' <<<"$changed" && reviewers+=" review-data"
grep -qE '^(docs/|apps/desktop/src/)|\.(svelte|css|html)$' <<<"$changed" && reviewers+=" review-web"

printf 'PR=%s\nTITLE=%s\nAUTHOR=%s\nSTATE=%s\nHEAD_SHA=%s\nBASE=%s\nMERGE_BASE=%s\nWORKTREE=%s\nOUT_DIR=%s\nRUN_CODE=%s\nREVIEWERS=%s\nALREADY_REVIEWED=%s\n' \
  "$pr" "$title" "$author" "$state" "$head" "$base" "$merge_base" "$wt" "$out" "$run_code" "$reviewers" "$already"
