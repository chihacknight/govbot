# Moving a fresh repo's originals from the `files` branch to `refs/govbot/files` (once per repo)

A fresh repo keeps its originals in `refs/govbot/files`. That ref isn't a branch, so a clone of the repo
(and actions/checkout, at any `fetch-depth`) never downloads them. Repos made fresh before this change keep
them on a `files` branch (`refs/heads/files`) instead. For those, extract, seed and `clear_and_reextract.sh`
stop, and extract's message names the command below.

The move points `refs/govbot/files` at the branch's commit and deletes the branch. It changes no commit and no
file. The originals stay where they are on GitHub, and only the name that reaches them changes. No file's bytes
are downloaded or sent.

## The rollout, in this order

From the moment the switch is merged, every repo still on a `files` branch stops at extract's "Repo layout"
step (a red run, nothing written) until it's moved. Extract runs after every format, not only at 08:00 UTC.
A repo converted by a tool that still writes `refs/heads/files` would stop the same way.

1. **Pause** the conversion of repos to fresh ones (no batch in flight).
2. **Merge** the switch.
3. **Move** every converted repo, right away, with the script (below).
4. **Switch the conversion tool** to `refs/govbot/files`. It's best to take `REF` from
   `actions/extract/utils/files_branch.py`, so the two can't disagree.
5. **Resume** conversions.

## The command

```bash
bash actions/extract/scripts/files_ref_move.sh govbot-data/fl-2027 govbot-data/az-58th-1st-regular …
```

It needs `gh` (logged in) and push access to each repo. Run it with bash. It handles one repo at a time,
stops at the first that fails, and prints one line per repo. For each repo, based on what the server has:

| The server has | The script |
|---|---|
| an extract run going or waiting | changes nothing: run it again after the run |
| no `files` branch | nothing to do (a moved repo, or one never on a branch) |
| the branch, no ref | **one atomic push**: the ref at the branch's commit, and the branch deleted. Each part has a lease: the ref must not exist yet, and the branch must still be at that commit. Either both happen or neither does. |
| the branch at the ref's commit, or behind it | deletes the branch, with a lease. This is a move that stopped halfway, possibly with extract writing to the ref since. |
| the branch with commits the ref doesn't have | changes nothing, and says so: a person decides |

- Only commits and folder names are fetched (`--filter=blob:none`), into a temporary folder that's removed
  afterwards.
- A repo it has moved shows one row in `git ls-remote <url> refs/heads/files refs/govbot/files`:
  `<commit> refs/govbot/files`.
- Running it again on a moved repo changes nothing.

## Afterwards

- The repo's next extract run reads and writes `refs/govbot/files`. Its log says `refs/govbot/files at <commit>`.
- Links of the form `https://raw.githubusercontent.com/<org>/<repo>/files/<path>` stop working. Use
  `https://raw.githubusercontent.com/<org>/<repo>/refs/govbot/files/<path>`. For a permanent link, use
  `https://raw.githubusercontent.com/<org>/<repo>/<commit>/<path>`, where `<commit>` is what
  `git ls-remote https://github.com/<org>/<repo> refs/govbot/files` prints.
- **Before the first fresh repo is archived** (moved to the archive org by a transfer): test on a scratch repo
  that `refs/govbot/files`, and the files only it reaches, survive a transfer and answer at the new name.
  The GitHub test made when the ref was adopted left the transfer out: no repo with this ref was being
  transferred then.
- Each `substance.jsonl` line still says `"branch": "files"`. In the schema that value now means
  `refs/govbot/files`, so no line changes.
