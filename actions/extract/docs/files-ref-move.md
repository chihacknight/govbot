# Moving a fresh repo's originals from the `files` branch to `refs/govbot/files` (once per repo)

A fresh repo keeps its originals in `refs/govbot/files`. That ref isn't a branch, so a clone of the repo
(and actions/checkout, at any `fetch-depth`) never downloads them. Repos made fresh before this change keep
them on a `files` branch (`refs/heads/files`) instead. For those, extract, seed and `clear_and_reextract.sh`
stop with a message naming this page.

The move points `refs/govbot/files` at the branch's commit, then deletes the branch. It changes no commit and
no file. The originals stay where they are on GitHub, and only the name that reaches them changes. No file's
bytes are downloaded or uploaded: the fetch below brings the folders and names only (`--filter=blob:none`,
depth 1).

**When:** after the change that switched extract to the ref is merged, and before the repo's next extract run.

- If the move comes later, that run stops at "Repo layout" and extracts nothing. The next run after the move
  carries on.
- If the move comes first, a run of the old extract stops while main's `substance.jsonl` points at a `files`
  branch the server no longer has. A repo with no `substance.jsonl` yet is the exception: there it would start
  a new `files` branch. So keep this order.

## The commands

Run them with **bash**: zsh reads `$T:r…` as a modifier, hence the `${T}`. Do one repo at a time. They need
push access to the repo.

```bash
set -euo pipefail
R=govbot-data/<repo>
URL=https://github.com/$R.git

# 0. No extract run going or waiting: both print 0.
gh run list -R "$R" --workflow extract-text.yml --status in_progress --json databaseId --jq length
gh run list -R "$R" --workflow extract-text.yml --status queued --json databaseId --jq length

# 1. Where the branch is.
T=$(git ls-remote "$URL" refs/heads/files | cut -f1)
[ -n "$T" ] || { echo "$R has no files branch: nothing to move"; exit 0; }

# 2. The same commit at refs/govbot/files. The push sends nothing: the server has the commit already.
D=$(mktemp -d); git init -q --bare "$D"
git -C "$D" fetch -q --depth 1 --filter=blob:none "$URL" refs/heads/files
git -C "$D" push -q "$URL" "${T}:refs/govbot/files"

# 3. Delete the branch, only once the ref is at its commit, and only while the branch is still there
#    (--force-with-lease: a branch that moved meanwhile is kept, and the push fails).
[ "$(git ls-remote "$URL" refs/govbot/files | cut -f1)" = "$T" ] || { echo "refs/govbot/files isn't at $T: branch kept"; exit 1; }
git -C "$D" push -q --force-with-lease="refs/heads/files:${T}" "$URL" :refs/heads/files

# 4. One row: "$T refs/govbot/files".
git ls-remote "$URL" refs/heads/files refs/govbot/files
```

Step 2 run a second time does nothing: the ref is already at that commit. If the ref is at a different commit,
the push is refused unless it only moves the ref forward. Check both refs (`git ls-remote "$URL" refs/heads/files
refs/govbot/files`) before deciding what to do.

## Afterwards

- The repo's next extract run reads and writes `refs/govbot/files`. Its log says `refs/govbot/files at <commit>`.
- Links of the form `https://raw.githubusercontent.com/<org>/<repo>/files/<path>` stop working. Use the commit:
  `https://raw.githubusercontent.com/<org>/<repo>/<commit>/<path>`, where `<commit>` is what
  `git ls-remote https://github.com/<org>/<repo> refs/govbot/files` prints.
- Each `substance.jsonl` line still says `"branch": "files"`. In the schema that value now means
  `refs/govbot/files`, so no line changes.
