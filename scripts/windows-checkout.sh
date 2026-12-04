#!/usr/bin/env bash
# Check out this repo on a Windows runner. Folders whose file names have ':' in them (test
# data such as `country:us/state:wy/...`), which Windows can't hold, are left out of the
# checkout and then written in govbot's Windows layout, with ':' as '_'.
#
# Run from an empty folder after fetching the commit to refs/ci, which a workflow does with:
#   git init -q . && git fetch -q --no-tags --depth=1 "https://github.com/$GITHUB_REPOSITORY.git" "+$GITHUB_SHA:refs/ci" && git show refs/ci:scripts/windows-checkout.sh | bash
#
# The sparse index keeps git from writing a ':' name even into its index. .git is removed
# afterwards: Cargo lists a package's files with libgit2, which can't read a sparse index.
set -euo pipefail

git config core.autocrlf false
git config core.longpaths true
git show refs/ci:scripts/windows_sparse_dirs.py > "$RUNNER_TEMP/windows_sparse_dirs.py"
git ls-tree -r --name-only refs/ci | python "$RUNNER_TEMP/windows_sparse_dirs.py" > "$RUNNER_TEMP/cone.txt"
git sparse-checkout init --cone --sparse-index
git sparse-checkout set --stdin < "$RUNNER_TEMP/cone.txt"
git checkout -q --force refs/ci
python "$RUNNER_TEMP/windows_sparse_dirs.py" --write-the-rest refs/ci
rm -rf .git
