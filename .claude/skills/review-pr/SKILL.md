---
name: review-pr
description: Review a govbot pull request locally with the repo's review agents (correctness, security, simplicity, plus data and web when those files change), verify what they find, and write one review file. Runs on this machine's Claude login, so no API keys in CI. Use for "/review-pr 354" or "review PR 354".
---

# Review a pull request locally

Argument: a PR number on chihacknight/govbot. Several numbers: review them one after another.

The reviewers live in `.claude/agents/review-*.md`. You run them, check what they say, and write the result. **You do not post anything** unless the person running you asked you to post (see the end).

## 1. Prepare

```bash
.claude/skills/review-pr/scripts/prepare.sh <pr>
```

It checks the PR out at its head in its own worktree (`~/.govbot/reviews/worktrees/pr-<n>`, never your working tree), finds the merge base and changed files, picks the reviewers by path, and says whether running the PR's code here is safe (`RUN_CODE=yes` only for repo collaborators). If `ALREADY_REVIEWED=yes`, this head was reviewed before: stop and say where the review is, unless asked to redo it.

## 2. Run the reviewers in parallel

Start every agent in `REVIEWERS` at once (one Agent call each, in one message, `subagent_type` = the agent's name). If those agent types are not available in this session (for example the repo was added with `--add-dir`), use `general-purpose` and paste the agent file's body (after the frontmatter) at the top of the prompt, with the model from its frontmatter. Give each the same brief:

```
PR #<n>: <title> (by <author>)
Worktree (PR head): <WORKTREE>   Merge base: <MERGE_BASE>   Base branch: <BASE>
Changed files:
<CHANGED list>
Output directory for any screenshots: <OUT_DIR>
Running code: <RUN_CODE>. If "no", do not run tests, builds or scripts from this PR: read only.
Work only inside the worktree. Do not edit, commit, push or post.
```

## 3. Verify

Reviewers are sometimes wrong. For every blocker and should-fix, open the code yourself and confirm it: is the line right, does the failure really happen, is it caused by this PR? Drop what does not hold up, and fold duplicates from different reviewers into one finding. Keep nits only if they are cheap and clear. Do not add findings of your own that no reviewer raised unless you are sure; label them "(lead)".

## 4. Write the review

Write `<OUT_DIR>/review.md`, and keep each reviewer's raw output next to it as `<OUT_DIR>/<agent>.md`:

```
<!-- govbot-review pr=<n> sha=<HEAD_SHA> -->
## Local review of #<n> at <short sha>

**Verdict:** ready / ready after fixes / needs work. One sentence on why.

| | Blocker | Should fix | Nit |
|---|---|---|---|
| (one row per reviewer that ran) |

### Findings
(verified findings, most severe first, each with Where / What / Failure / Fix and which reviewer raised it)

### What was checked
(one line per reviewer: what it read and ran; say if code was not run because RUN_CODE=no)

<sub>Automated review by govbot's review agents (`.claude/agents/review-*.md`), run locally with `/review-pr`. Dropped after verification: <count>.</sub>
```

No em dashes. Plain, short sentences. Then report the verdict and the path in two lines.

## 5. Posting (only when asked)

Post only if the person running you explicitly asked for it. Post one comment per PR and edit it on later runs, so a PR never collects a pile of reviews:

```bash
id=$(gh api "repos/chihacknight/govbot/issues/<n>/comments" --paginate \
  --jq '[.[] | select(.body | startswith("<!-- govbot-review pr=<n> "))][0].id // empty')
if [ -n "$id" ]; then gh api -X PATCH "repos/chihacknight/govbot/issues/comments/$id" -F body=@<OUT_DIR>/review.md
else gh pr comment <n> --repo chihacknight/govbot --body-file <OUT_DIR>/review.md; fi
```

Never approve, request changes, merge or push.
