#!/usr/bin/env bash
#
# Clone the data repos the site build reads, without the bill originals.
#
# The site reads each bill's metadata.json and logs, never the originals in files/
# (the PDFs, HTML and XML the states published, and our *_extracted.txt texts).
# `govbot clone all` takes every file and 50 commits of history, and the runner ran
# out of disk ("No space left on device", 2026-11-28 and 2026-12-06). This takes one
# commit of the default branch and only the files outside files/: git's blob-less,
# sparse clone, with the files fetched 2,000 per request. Measured 2026-12-07:
# govbot-archive/wy-2026, 1.7 MB downloaded (85 MB on GitHub); govbot-data/ma-194th,
# 18 MB downloaded in 13 requests and 15 s, 138 MB on disk (2.4 GB on GitHub).
#
# No hidden downloads: in a blob-less clone, any git command that reads a file's
# contents or size quietly downloads it. Before the checkout each clone forgets where
# to fetch missing files from, so such a command (the checkout included) fails
# ("could not get object info") instead of downloading the originals.
#
# Every repo that doesn't clone is named in the step summary and in the log, under
# what happened: not on GitHub, on GitHub but empty, or failed (and why). Required
# repos are kept apart: the first repo govbot lists for a state (its history repo, or
# its only repo), which `govbot clone` stops on. A required repo that doesn't clone,
# for any reason, means the history of its state (or, for a one-repo state, the whole
# state) is gone from the site: that is an ::error::. Any other repo that doesn't
# clone (e.g. a session pair listed before it was created) is a ::warning::. Without
# a credential helper (as on the runner), GitHub answers a missing repo by asking for
# a username, which GIT_TERMINAL_PROMPT=0 turns into "could not read Username ...
# terminal prompts disabled"; every data repo is public, so that answer means "not on
# GitHub" too.
#
# Where it clones from: https://github.com/<owner>/<name>.git, for every repo.
# GOVBOT_REPO_URL_TEMPLATE, which points `govbot clone` at another host, is NOT
# followed here (the deploy never sets it). GOVBOT_CLONE_BASE_URL replaces
# https://github.com (e.g. file:///path/to/mirrors, which the offline test uses; a
# trailing / is dropped). The summary then names that address, and "not on GitHub"
# in it means "not at that address".
#
# Nothing that holds data is deleted. A folder that already exists (a rerun into the
# same place; never in CI, which starts empty) is left alone, and the build reads it
# as it is, not refreshed: it is listed apart, as "already there", because it is in
# the site. A clone that fails partway is moved to <repos_dir>.failed/, never deleted.
# The one thing removed: the clone just made of a repo that is on GitHub but empty
# (created, nothing pushed yet), after checking it holds no commit and no file.
#
# usage: govbot clone --list --json --no-sizes \
#          | jq -r '.locales[].repos | to_entries[]
#                  | "\(.value.repo) \(.value.folder) \(if .key == 0 then "required" else "optional" end)"' \
#          | bash scripts/clone_data_repos.sh <repos_dir>
#
# Input: one "<owner>/<name> <folder> [required|optional]" per line; a line without the
# third word counts as required, so a caller that leaves it out gets errors, not
# silence. Clones 4 at a time.
# Exit status: 0 even when some repos fail (the caller decides what is enough);
# not 0 when the folder argument is missing or no repos came in on stdin.

set -uo pipefail

repos_dir=${1:?usage: clone_data_repos.sh <repos_dir> (repo and folder lines on stdin)}
mkdir -p "$repos_dir"
REPOS_DIR=$(cd "$repos_dir" && pwd)
# The per-repo logs and result lists, in $TMPDIR (macOS's mktemp ignores it without a
# template); removed when the script ends.
RESULTS=$(mktemp -d "${TMPDIR:-/tmp}/clone_data_repos.XXXXXX")
trap 'rm -rf "$RESULTS"' EXIT
# A repo that doesn't exist answers "not found", or asks for a username when there's
# no credential helper; never wait for a password. A local or SSH address that doesn't
# exist answers "does not appear to be a git repository".
GIT_TERMINAL_PROMPT=0
BASE_URL=${GOVBOT_CLONE_BASE_URL:-https://github.com}
while [ "${BASE_URL%/}" != "$BASE_URL" ]; do BASE_URL=${BASE_URL%/}; done
export REPOS_DIR RESULTS GIT_TERMINAL_PROMPT BASE_URL

clone_one() {
  local repo=$1 folder=$2 need=${3:-required}
  local dir="$REPOS_DIR/$folder" log="$RESULTS/$folder.log"
  if [ -e "$dir" ]; then
    echo "$repo (folder $folder)" >> "$RESULTS/already_there"
    return 0
  fi
  if ! git clone -q --depth 1 --filter=blob:none --no-checkout --single-branch \
        "$BASE_URL/$repo.git" "$dir" 2> "$log"; then
    if grep -q -i -e "not found" -e "terminal prompts disabled" \
         -e "does not appear to be a git repository" "$log"; then
      if [ "$need" = optional ]; then
        echo "$repo" >> "$RESULTS/missing"
      else
        echo "$repo" >> "$RESULTS/missing_required"
      fi
    else
      failed "$repo" "$need" "$(tail -1 "$log")"
    fi
    return 0
  fi
  # An empty repo (created, nothing pushed yet) clones without error but has no commit.
  # Say so, rather than fail later on a confusing "pathspec did not match", and remove
  # the clone just made: it holds no commit, and a rerun would set aside another.
  if ! git -C "$dir" rev-parse -q --verify HEAD > /dev/null; then
    if [ -z "$(git -C "$dir" rev-list --all 2>/dev/null)" ] \
       && [ "$(ls -A "$dir")" = .git ] && rm -rf "$dir"; then
      if [ "$need" = optional ]; then
        echo "$repo" >> "$RESULTS/empty"
      else
        echo "$repo" >> "$RESULTS/empty_required"
      fi
    else
      set_aside "$repo" "$folder" "$need" "it has no commit on its default branch"
    fi
    return 0
  fi
  # Fetch every file outside files/, 2,000 per request, one request after another.
  # Left to itself, git's checkout can fetch them one request per file (MA 194th:
  # 22,554 requests); all in one request is more than GitHub takes ("Broken pipe").
  local ids="$RESULTS/$folder.ids" chunk
  git -C "$dir" ls-tree -r HEAD \
    | awk -F '\t' '$2 !~ /(^|\/)files\// { split($1, f, " "); if (f[2] == "blob") print f[3] }' \
    > "$ids"
  split -l 2000 "$ids" "$ids."
  for chunk in "$ids".*; do
    [ -s "$chunk" ] || continue
    if ! git -C "$dir" -c fetch.negotiationAlgorithm=noop fetch -q origin --no-tags \
         --no-write-fetch-head --recurse-submodules=no --filter=blob:none --stdin \
         < "$chunk" 2>> "$log"; then
      set_aside "$repo" "$folder" "$need" "fetching its files failed: $(tail -1 "$log")"
      return 0
    fi
  done
  # No hidden downloads (see the top of this file), from here on: the checks and the
  # checkout below fail instead of fetching, if anything they need is still missing.
  git -C "$dir" config --unset remote.origin.promisor
  git -C "$dir" config --unset remote.origin.partialclonefilter
  # Every file asked for must have arrived. A fetch can deliver less than it was asked
  # for without failing, and git's checkout then only prints "unable to read sha1
  # file" for each missing file and still exits 0: those bills would be silently
  # absent from the site while the repo counts as cloned.
  local asked missing
  asked=$(wc -l < "$ids" | tr -d ' ')
  missing=$(git -C "$dir" cat-file --batch-check < "$ids" | awk '$2 == "missing"' | wc -l | tr -d ' ')
  if [ "$missing" != 0 ]; then
    set_aside "$repo" "$folder" "$need" "$missing of its $asked files outside files/ didn't arrive"
    return 0
  fi
  local branch
  branch=$(git -C "$dir" symbolic-ref --short HEAD)
  if ! { git -C "$dir" sparse-checkout set --no-cone '/*' '!files/' \
         && git -C "$dir" checkout -q "$branch"; } 2>> "$log"; then
    set_aside "$repo" "$folder" "$need" "the checkout failed: $(tail -1 "$log")"
    return 0
  fi
  if grep -q "unable to read" "$log"; then  # the second guard: see "Every file asked for" above
    set_aside "$repo" "$folder" "$need" "the checkout couldn't read $(grep -c "unable to read" "$log") files"
    return 0
  fi
  echo "$repo" >> "$RESULTS/cloned"
}

# A clone that failed partway is moved out of the repos folder (never deleted), so
# nothing reads half a repo and the caller's count of cloned repos stays true.
# Each one gets a new folder of its own (repos.failed/<folder>.XXXXXX/<folder>), so a
# rerun into the same place never nests one inside another or fails on a name taken.
set_aside() {
  local repo=$1 folder=$2 need=$3 why=$4 aside
  if mkdir -p "$REPOS_DIR.failed" \
     && aside=$(mktemp -d "$REPOS_DIR.failed/$folder.XXXXXX") \
     && mv "$REPOS_DIR/$folder" "$aside/"; then
    failed "$repo" "$need" "$why (what came down is in $aside/$folder)"
  else
    failed "$repo" "$need" "$why; it could NOT be moved out of $REPOS_DIR, so it is still there and wrongly counted as cloned"
    echo "::error::$repo: a half clone could not be moved out of $REPOS_DIR and is counted as cloned"
  fi
}

# A repo that didn't clone, for any reason other than missing or empty: kept apart when
# it is required, so it gets an ::error:: (e.g. MA's history repo cut off mid-fetch by a
# full disk or "Broken pipe", the very failure this script exists for).
failed() {
  local repo=$1 need=$2 why=$3
  if [ "$need" = optional ]; then
    echo "$repo: $why" >> "$RESULTS/failed"
  else
    echo "$repo: $why" >> "$RESULTS/failed_required"
  fi
}
export -f clone_one set_aside failed

input=$(grep -v '^[[:space:]]*$' || true)
if [ -z "$input" ]; then
  echo "::error::clone_data_repos.sh: no repos on stdin"
  exit 2
fi
asked=$(printf '%s\n' "$input" | wc -l | tr -d ' ')

df -h "$REPOS_DIR" | tail -1
printf '%s\n' "$input" \
  | xargs -P 4 -L 1 bash -c 'clone_one "$1" "$2" "${3:-}"' _
df -h "$REPOS_DIR" | tail -1

count() { [ -f "$RESULTS/$1" ] && wc -l < "$RESULTS/$1" | tr -d ' ' || echo 0; }
cloned=$(count cloned) already_there=$(count already_there) missing=$(count missing) missing_required=$(count missing_required) empty=$(count empty) empty_required=$(count empty_required)
empty_all=$((empty + empty_required)) failed=$(count failed) failed_required=$(count failed_required)
failed_all=$((failed + failed_required))

{
  echo "### Data repos for the site (one commit each, without files/)"
  echo
  if [ "$BASE_URL" != https://github.com ]; then
    echo "Cloned from $BASE_URL (GOVBOT_CLONE_BASE_URL), not GitHub: \"not on GitHub\" below means not at that address."
    echo
  fi
  echo "Asked for $asked; cloned $cloned ($(du -sh "$REPOS_DIR" | cut -f1) on disk); already there $already_there; required but not on GitHub $missing_required; not on GitHub $missing; empty $empty_all; failed $failed_all."
  if [ "$already_there" != 0 ]; then
    echo
    echo "**Already there** (left alone; the site reads the folder as it is, not refreshed):"
    sort "$RESULTS/already_there" | sed 's/^/- /'
  fi
  if [ "$missing_required" != 0 ]; then
    echo
    echo "**Required but not on GitHub** (a state's history repo or only repo, which \`govbot clone\` stops on; renamed or made private?):"
    sort "$RESULTS/missing_required" | sed 's/^/- /'
  fi
  if [ "$missing" != 0 ]; then
    echo
    echo "**Not on GitHub** (listed in jurisdictions.yml or archive-repos.json, but GitHub has no such public repo):"
    sort "$RESULTS/missing" | sed 's/^/- /'
  fi
  if [ "$empty_all" != 0 ]; then
    echo
    echo "**On GitHub but empty** (created, nothing pushed yet; not in the site):"
    { [ "$empty_required" = 0 ] || sed 's/$/ (required)/' "$RESULTS/empty_required"
      [ "$empty" = 0 ] || cat "$RESULTS/empty"; } | sort | sed 's/^/- /'
  fi
  if [ "$failed_all" != 0 ]; then
    echo
    echo "**Failed:**"
    { [ "$failed_required" = 0 ] || sed 's/^\([^:]*\):/\1 (required):/' "$RESULTS/failed_required"
      [ "$failed" = 0 ] || cat "$RESULTS/failed"; } | sort | sed 's/^/- /'
  fi
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"

[ "$already_there" = 0 ] || sort "$RESULTS/already_there" | sed 's/^/::warning::already there, not refreshed; the site reads it as it is: /'
[ "$missing_required" = 0 ] || sort "$RESULTS/missing_required" | sed 's/^/::error::a required repo is not on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: /'
[ "$missing" = 0 ] || sort "$RESULTS/missing" | sed 's/^/::warning::not on GitHub, not in the site: /'
[ "$empty_required" = 0 ] || sort "$RESULTS/empty_required" | sed 's/^/::error::a required repo is empty on GitHub, so the history of its state (for a one-repo state, the whole state) is missing from the site: /'
[ "$empty" = 0 ] || sort "$RESULTS/empty" | sed 's/^/::warning::empty on GitHub (nothing pushed yet), not in the site: /'
[ "$failed_required" = 0 ] || sort "$RESULTS/failed_required" | sed 's/^/::error::a required repo did not clone, so the history of its state (for a one-repo state, the whole state) is missing from the site: /'
[ "$failed" = 0 ] || sort "$RESULTS/failed" | sed 's/^/::warning::did not clone, not in the site: /'
exit 0
