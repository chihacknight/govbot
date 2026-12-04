#!/usr/bin/env bash
# Check out a pull request for a local review and pick its reviewers.
# Usage: prepare.sh <pr-number>   (run from anywhere inside a govbot clone)
# Prints KEY=VALUE lines: PR, TITLE, AUTHOR, HEAD_SHA, BASE, MERGE_BASE, WORKTREE, OUT_DIR,
# RUN_CODE (yes only when the author is a repo collaborator), REVIEWERS, ALREADY_REVIEWED, and CHANGED (one per file).
# Reviews never leave this machine from here: nothing is posted.
set -euo pipefail

pr="${1:?usage: prepare.sh <pr-number>}"
[[ "$pr" =~ ^[0-9]+$ ]] || { echo "not a PR number: $pr" >&2; exit 2; }

repo_root="$(git rev-parse --show-toplevel)"
# Every worktree shares one .git; use the main checkout as the anchor.
common="$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir)"
nwo="$(gh repo view --json nameWithOwner -q .nameWithOwner)"
home_dir="${GOVBOT_REVIEW_DIR:-$HOME/.govbot/reviews}"

json="$(gh pr view "$pr" --repo "$nwo" --json title,author,headRefOid,baseRefName,state)"
title="$(jq -r .title <<<"$json")"
author="$(jq -r .author.login <<<"$json")"
head="$(jq -r .headRefOid <<<"$json")"
base="$(jq -r .baseRefName <<<"$json")"

git --git-dir="$common" fetch -q origin "$base" "pull/$pr/head:refs/review/pr-$pr"
[ "$(git --git-dir="$common" rev-parse "refs/review/pr-$pr")" = "$head" ] || { echo "fetched head does not match $head; retry" >&2; exit 1; }
merge_base="$(git --git-dir="$common" merge-base "origin/$base" "$head")"

wt="$home_dir/worktrees/pr-$pr"
if [ -d "$wt" ]; then
  git -C "$wt" checkout -q --detach "$head"
  git -C "$wt" clean -qfdx -e node_modules -e target
else
  mkdir -p "$home_dir/worktrees"
  git --git-dir="$common" worktree add -q --detach "$wt" "$head"
fi

out="$home_dir/pr-$pr/${head:0:7}"
already=no; [ -f "$out/review.md" ] && already=yes
mkdir -p "$out"

# Running a PR's code (tests, builds) on this machine is only safe for people with push access.
run_code=no
gh api "repos/$nwo/collaborators/$author" --silent 2>/dev/null && run_code=yes

changed="$(git -C "$wt" diff --name-only "$merge_base" "$head")"
reviewers="review-correctness review-security review-simplicity"
grep -qE '^(actions/|schemas/|scripts/|catalog\.json$|llms\.txt$|.*jurisdictions.*\.ya?ml$|\.github/workflows/)' <<<"$changed" && reviewers+=" review-data"
grep -qE '^(docs/|apps/desktop/src/)|\.(svelte|css|html)$' <<<"$changed" && reviewers+=" review-web"

printf 'PR=%s\nTITLE=%s\nAUTHOR=%s\nHEAD_SHA=%s\nBASE=%s\nMERGE_BASE=%s\nWORKTREE=%s\nOUT_DIR=%s\nRUN_CODE=%s\nREVIEWERS=%s\nALREADY_REVIEWED=%s\n' \
  "$pr" "$title" "$author" "$head" "$base" "$merge_base" "$wt" "$out" "$run_code" "$reviewers" "$already"
sed 's/^/CHANGED=/' <<<"$changed"
