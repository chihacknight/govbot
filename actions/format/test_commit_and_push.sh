#!/usr/bin/env bash
# Offline test for commit_and_push.sh: real git repos, a bare origin, "the run" (a depth-1 clone,
# as the data repos' workflows check out) and a second clone that pushes while the run formats.
# Run: bash actions/format/test_commit_and_push.sh   (KEEP_TMP=1 keeps the repos)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/commit_and_push.sh"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT
fails=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
REAL_GIT="$(command -v git)"

BILL="country:us/state:usa/sessions/119/bills/hr1"
BILL2="country:us/state:usa/sessions/119/bills/hr2"
VLOG="$BILL/logs/vote_event_logs.jsonl"

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

setup() {  # <name> -> $D (its folder), $R (the run's clone), $O (the other clone), $ORIGIN
  D="$TMP/$1"; mkdir -p "$D"
  ORIGIN="$D/origin.git"
  git init -q --bare -b main "$ORIGIN"
  git clone -q "$ORIGIN" "$D/seed" 2>/dev/null
  mkdir -p "$D/seed/$BILL/logs" "$D/seed/$BILL2" "$D/seed/.windycivi"
  echo '{"title": "v1", "_processing": {"logs_latest_update": "s1"}}' > "$D/seed/$BILL/metadata.json"
  echo '{"title": "hr2 v1"}' > "$D/seed/$BILL2/metadata.json"
  echo '{"motion": "seed"}' > "$D/seed/$VLOG"
  echo seed-sha > "$D/seed/.windycivi/last-processed-sha"
  git -C "$D/seed" add -A && git -C "$D/seed" commit -q -m seed && git -C "$D/seed" push -q origin HEAD:main 2>/dev/null
  git clone -q --depth 1 "file://$ORIGIN" "$D/run" 2>/dev/null
  git clone -q "$ORIGIN" "$D/other" 2>/dev/null
  R="$D/run"; O="$D/other"
}
other_push() {  # <message>: commit everything the other clone changed and push it
  git -C "$O" add -A && git -C "$O" commit -q -m "$1" && git -C "$O" push -q origin HEAD:main 2>/dev/null
}
run_script() {  # [env...]: run commit_and_push.sh in the run's clone; output in $D/out, exit code in $rc
  (cd "$R" && env STATE=usa FORCE_UPDATE=false "$@" bash "$SCRIPT" >"$D/out" 2>&1); rc=$?
}
# A fake git for the run: its first push is refused, after the other clone pushes (the retry loop's case)
fake_push_race() {
  mkdir -p "$D/bin"
  cat > "$D/bin/git" <<EOF
#!/usr/bin/env bash
if [ "\$1" = push ] && [ ! -e "$D/raced" ]; then
  touch "$D/raced"
  "$REAL_GIT" -C "$O" push -q origin HEAD:main 2>/dev/null
  echo "fake: push refused, the other clone got there first" >&2
  exit 1
fi
exec "$REAL_GIT" "\$@"
EOF
  chmod +x "$D/bin/git"
}
# Commits anywhere (the run's clone, all refs, and origin) with a file holding a conflict-marker line
marker_commits() {
  local n=0 repo c
  for repo in "$R" "$ORIGIN"; do
    for c in $(git -C "$repo" rev-list --all); do
      git -C "$repo" grep -q -E '^(<{7,}|>{7,}) ' "$c" -- ':!*/files/*' 2>/dev/null && n=$((n + 1))
    done
  done
  echo "$n"
}
origin_head() { git -C "$ORIGIN" rev-parse main; }
merging() { git -C "$R" rev-parse -q --verify MERGE_HEAD >/dev/null && echo merging || echo clean; }

echo "the old inline logic commits conflict markers (both sides append to one vote log)"
setup old
echo '{"motion": "other"}' >> "$O/$VLOG"; other_push extraction
echo '{"motion": "run"}' >> "$R/$VLOG"
( cd "$R"; git add -A; git commit -q -m run
  git fetch -q --unshallow origin +refs/heads/main:refs/remotes/origin/main
  git pull -q --no-rebase origin main >/dev/null 2>&1 || {
    git checkout --theirs "**/files/" 2>/dev/null || true
    git checkout --ours .windycivi/ 2>/dev/null || true
    git add -A; git commit -q --no-edit -m "🔄 Auto-merge: kept scraper data + extraction metadata + files"; } )
expect "markers committed (the bug this fixes)" "$([ "$(marker_commits)" -gt 0 ] && echo yes || echo no)" yes

echo "a vote-log conflict after the first pull: fails, pushes nothing, commits no markers"
setup vlog
echo '{"motion": "other"}' >> "$O/$VLOG"; other_push extraction
before="$(origin_head)"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "exit 1" "$rc" 1
expect "origin untouched" "$(origin_head)" "$before"
expect "no commit with markers" "$(marker_commits)" 0
expect "merge aborted" "$(merging)" clean
expect "the run's commit is left as it was" "$(git -C "$R" log -1 --format=%s)" "Automated OpenStates data update for usa"
expect "::error:: names the log" "$(grep -c "^::error::  $VLOG\$" "$D/out")" 1
expect "called an unresolved conflict, not markers" "$(grep -c '^::error::Unresolved conflict in 1 file(s)' "$D/out")" 1

echo "a vote-log conflict in the push-retry loop: the same"
setup vlog-retry; fake_push_race
echo '{"motion": "other"}' >> "$O/$VLOG"; git -C "$O" commit -qam extraction   # pushed by the fake git
echo '{"motion": "run"}' >> "$R/$VLOG"
PATH="$D/bin:$PATH" run_script
expect "exit 1" "$rc" 1
expect "the race happened" "$([ -e "$D/raced" ] && echo yes || echo no)" yes
expect "origin has only the other clone's push" "$(origin_head)" "$(git -C "$O" rev-parse HEAD)"
expect "no commit with markers" "$(marker_commits)" 0
expect "merge aborted" "$(merging)" clean
expect "::error:: names the log" "$(grep -c "^::error::  $VLOG\$" "$D/out")" 1

echo "a metadata.json (and .windycivi/) conflict still resolves as before"
setup meta
echo '{"title": "v1", "_processing": {"logs_latest_update": "s1", "text_extraction_latest_update": "E1"}}' > "$O/$BILL/metadata.json"
echo other-sha > "$O/.windycivi/last-processed-sha"
echo '{"title": "hr2 extracted"}' > "$O/$BILL2/metadata.json"
other_push extraction
echo '{"title": "v2", "_processing": {"logs_latest_update": "s2"}}' > "$R/$BILL/metadata.json"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script SCRAPER_DATA_SHA=run-sha
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "the auto-merge commit" "$(git -C "$ORIGIN" log -1 --format=%s main)" "🔄 Auto-merge: kept scraper data + extraction metadata + files"
expect "our data, our logs stamp, extraction's stamp" \
  "$(git -C "$ORIGIN" show "main:$BILL/metadata.json" | jq -c '[.title, ._processing.logs_latest_update, ._processing.text_extraction_latest_update]')" \
  '["v2","s2","E1"]'
expect ".windycivi/ keeps ours" "$(git -C "$ORIGIN" show main:.windycivi/last-processed-sha)" run-sha
expect "the other side's other change kept" "$(git -C "$ORIGIN" show "main:$BILL2/metadata.json")" '{"title": "hr2 extracted"}'
expect "the run's vote line kept" "$(git -C "$ORIGIN" show "main:$VLOG" | tail -1)" '{"motion": "run"}'
expect "no commit with markers" "$(marker_commits)" 0

echo "a metadata.json conflict in the push-retry loop still resolves"
setup meta-retry; fake_push_race
echo '{"title": "v1", "_processing": {"logs_latest_update": "s1", "text_extraction_latest_update": "E1"}}' > "$O/$BILL/metadata.json"
git -C "$O" commit -qam extraction   # pushed by the fake git
echo '{"title": "v2", "_processing": {"logs_latest_update": "s2"}}' > "$R/$BILL/metadata.json"
PATH="$D/bin:$PATH" run_script
expect "exit 0" "$rc" 0
expect "pushed on attempt 2" "$(grep -c 'pushed successfully (attempt 2)' "$D/out")" 1
expect "resolved" "$(git -C "$ORIGIN" show "main:$BILL/metadata.json" | jq -c '[.title, ._processing.text_extraction_latest_update]')" '["v2","E1"]'
expect "no commit with markers" "$(marker_commits)" 0

echo "old marker damage already on the remote doesn't stop a merge"
setup old-damage
printf '{"motion": "a"}\n<<<<<<< HEAD\n{"motion": "b"}\n=======\n{"motion": "c"}\n>>>>>>> abc\n' > "$O/$BILL2/vote_event_logs.jsonl"
echo '{"title": "v1", "_processing": {"logs_latest_update": "s1", "text_extraction_latest_update": "E1"}}' > "$O/$BILL/metadata.json"
other_push "old damage"
echo '{"title": "v2", "_processing": {"logs_latest_update": "s2"}}' > "$R/$BILL/metadata.json"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"

echo "no conflict: unchanged (a plain merge, then push)"
setup plain
echo '{"title": "hr2 extracted"}' > "$O/$BILL2/metadata.json"; other_push extraction
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "a merge commit" "$(git -C "$ORIGIN" rev-list --parents -n1 main | wc -w | tr -d ' ')" 3
expect "the run's commit" "$(git -C "$ORIGIN" log -1 --format=%s main^1)" "Automated OpenStates data update for usa"
expect "both changes" "$(git -C "$ORIGIN" show "main:$BILL2/metadata.json") $(git -C "$ORIGIN" show "main:$VLOG" | tail -1)" \
  '{"title": "hr2 extracted"} {"motion": "run"}'

echo "nothing new on origin: one commit, pushed"
setup linear
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script SCRAPER_DATA_SHA=run-sha
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "one parent" "$(git -C "$ORIGIN" rev-list --parents -n1 main | wc -w | tr -d ' ')" 2
expect "last-processed-sha recorded" "$(git -C "$ORIGIN" show main:.windycivi/last-processed-sha)" run-sha

echo "nothing changed: nothing committed"
setup nothing
before="$(origin_head)"
run_script
expect "exit 0" "$rc" 0
expect "No changes to commit" "$(grep -c '^No changes to commit$' "$D/out")" 1
expect "origin untouched" "$(origin_head)" "$before"

echo "a staged file with a marker line is never committed"
setup staged
printf '{"motion": "a"}\n<<<<<<< HEAD\n{"motion": "b"}\n' >> "$R/$VLOG"
before="$(git -C "$R" rev-parse HEAD)"
run_script
expect "exit 1" "$rc" 1
expect "no commit made" "$(git -C "$R" rev-parse HEAD)" "$before"
expect "::error:: names the log" "$(grep -c "^::error::  $VLOG\$" "$D/out")" 1

echo "a saved original (*/files/) may hold such lines"
setup original
mkdir -p "$R/$BILL/files"
printf 'Section 1.\n<<<<<<< not a conflict\n=======\n>>>>>>> a page of the bill\n' > "$R/$BILL/files/hr1.txt"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"

echo "a local commit with a marker line is never pushed"
setup pushed
printf '<<<<<<< HEAD\n' >> "$R/$BILL2/metadata.json"; git -C "$R" commit -qam "damaged before the run"
echo '{"motion": "run"}' >> "$R/$VLOG"
before="$(origin_head)"
run_script
expect "exit 1" "$rc" 1
expect "origin untouched" "$(origin_head)" "$before"
expect "::error:: names the file" "$(grep -c "^::error::  $BILL2/metadata.json\$" "$D/out")" 1

seed_more() {  # <message>: commit what the test added to the seed, push it, and bring both clones up to date
  git -C "$D/seed" add -A && git -C "$D/seed" commit -qm "$1" && git -C "$D/seed" push -q origin HEAD:main 2>/dev/null
  git -C "$R" pull -q --no-rebase origin main >/dev/null 2>&1; git -C "$O" pull -q --no-rebase origin main >/dev/null 2>&1
}

echo "a .windycivi/ file ours deleted and theirs changed: our delete wins (format removed it)"
setup ours-deleted
mkdir -p "$D/seed/.windycivi/errors"
echo '{"hr1": ["title"]}' > "$D/seed/.windycivi/errors/kept_empty_fields.json"
seed_more "kept empty"
echo '{"hr1": ["title", "abstract"]}' > "$O/.windycivi/errors/kept_empty_fields.json"
echo other-sha > "$O/.windycivi/last-processed-sha"
other_push "other run"
git -C "$R" rm -q .windycivi/errors/kept_empty_fields.json   # format's _write_or_remove: nothing kept empty
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script SCRAPER_DATA_SHA=run-sha
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "our delete kept" "$(git -C "$ORIGIN" cat-file -e main:.windycivi/errors/kept_empty_fields.json 2>/dev/null && echo there || echo gone)" gone
expect "the rest of .windycivi/ keeps ours" "$(git -C "$ORIGIN" show main:.windycivi/last-processed-sha)" run-sha
expect "no commit with markers" "$(marker_commits)" 0

echo "a files/ conflict keeps extraction's side (the old \"**/files/\" matched no path)"
setup files-conflict
mkdir -p "$D/seed/$BILL/files"; echo "seed text" > "$D/seed/$BILL/files/hr1.txt"
seed_more files
echo "extraction's text" > "$O/$BILL/files/hr1.txt"; other_push extraction
echo "run's text" > "$R/$BILL/files/hr1.txt"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "extraction's side" "$(git -C "$ORIGIN" show "main:$BILL/files/hr1.txt")" "extraction's text"

echo "a path with a non-ASCII character is named as it is, and checked"
ULOG="country:us/state:usa/sessions/119/bills/hr1-año/logs/vote_event_logs.jsonl"
setup non-ascii
mkdir -p "$D/seed/$(dirname "$ULOG")"; echo '{"motion": "seed"}' > "$D/seed/$ULOG"
seed_more año
echo '{"motion": "other"}' >> "$O/$ULOG"; other_push extraction
echo '{"motion": "run"}' >> "$R/$ULOG"
run_script
expect "a conflict: exit 1" "$rc" 1
expect "::error:: names the path unquoted" "$(grep -c "^::error::  $ULOG\$" "$D/out")" 1
expect "no commit with markers" "$(marker_commits)" 0
setup non-ascii-staged
mkdir -p "$R/$(dirname "$ULOG")"; printf '{"motion": "a"}\n<<<<<<< HEAD\n' > "$R/$ULOG"
before="$(origin_head)"
run_script
expect "a staged marker: exit 1" "$rc" 1
expect "::error:: names it" "$(grep -c "^::error::  $ULOG\$" "$D/out")" 1
expect "origin untouched" "$(origin_head)" "$before"

echo "the scraper's clone in the workspace is never committed"
setup scraper-data
git init -q -b main "$R/scraper-data"; echo x > "$R/scraper-data/f"
git -C "$R/scraper-data" add -A && git -C "$R/scraper-data" commit -qm scrape
echo '{"title": "v1", "_processing": {"logs_latest_update": "s1", "text_extraction_latest_update": "E1"}}' > "$O/$BILL/metadata.json"
other_push extraction
echo '{"title": "v2", "_processing": {"logs_latest_update": "s2"}}' > "$R/$BILL/metadata.json"
run_script
expect "exit 0 (a conflict: the merge's git add -A ran)" "$rc" 0
expect "the auto-merge commit" "$(git -C "$ORIGIN" log -1 --format=%s main)" "🔄 Auto-merge: kept scraper data + extraction metadata + files"
expect "no scraper-data on origin" "$(git -C "$ORIGIN" ls-tree main scraper-data | wc -l | tr -d ' ')" 0

echo "markers already on origin/main: the error says so"
setup old-damage-touched
printf '{"motion": "a"}\n<<<<<<< HEAD\n{"motion": "b"}\n>>>>>>> abc\n' > "$D/seed/$BILL2/vote_event_logs.jsonl"
seed_more damage
before="$(origin_head)"
echo '{"motion": "run"}' >> "$R/$BILL2/vote_event_logs.jsonl"
run_script
expect "exit 1" "$rc" 1
expect "origin untouched" "$(origin_head)" "$before"
expect "says it was already there" "$(grep -c "1 of them already had markers on origin/main before tonight's commit" "$D/out")" 1
setup new-damage
printf '<<<<<<< HEAD\n' >> "$R/$BILL2/metadata.json"; git -C "$R" commit -qam "damaged before the run"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "new damage: exit 1, no old-damage note" "$rc $(grep -c 'already had markers on origin/main' "$D/out")" "1 0"

echo ".windycivi/originals_too_big.jsonl, changed on both sides: both sides' lines, not ours alone"
setup too-big-list
line() {  # <bill> <sha char> <seen_at> [kept_at]
  jq -nc --arg b "$BILL_DIR/$1" --arg u "https://example.org/$1.pdf" --arg s "$(printf "$2%.0s" $(seq 64))" \
    --arg t "$3" --arg k "${4:-}" \
    '{bill: $b, url: $u, sha256: $s, path: null, seen_at: $t, kept_at: (if $k == "" then null else $k end), kept_sha256_verified: ($k != "")}'
}
BILL_DIR="country:us/state:usa/sessions/119/bills"
line hr1 a 2027-01-01T00:00:00Z > "$D/seed/.windycivi/originals_too_big.jsonl"
seed_more "listed"
{ line hr1 a 2027-01-01T00:00:00Z; line hr1 a 2027-01-02T00:00:00Z https://x/kept; line hr2 b 2027-01-03T00:00:00Z; } > "$O/.windycivi/originals_too_big.jsonl"
other_push "extract listed and kept"
line hr3 c 2027-01-04T00:00:00Z >> "$R/.windycivi/originals_too_big.jsonl"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "said so" "$(grep -c "Kept both sides' lines of .windycivi/originals_too_big.jsonl" "$D/out")" 1
expect "one line per file, hr1 with its copy" "$(git -C "$ORIGIN" show main:.windycivi/originals_too_big.jsonl | jq -r '[(.bill | split("/") | last), (.kept_at // "none")] | join(" ")' | tr '\n' ,)" "hr1 https://x/kept,hr2 none,hr3 none,"
expect "no commit with markers" "$(marker_commits)" 0
setup too-big-list-bad-lines  # a conflict marker and a cut line on extract's side: pushed, the marker gone
line hr1 a 2027-01-01T00:00:00Z > "$D/seed/.windycivi/originals_too_big.jsonl"
seed_more "listed"
{ echo '<<<<<<< HEAD'; printf '{"bill": "cut'; } >> "$O/.windycivi/originals_too_big.jsonl"; other_push "bad lines"
line hr3 c 2027-01-04T00:00:00Z >> "$R/.windycivi/originals_too_big.jsonl"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "exit 0" "$rc" 0
expect "pushed" "$(origin_head)" "$(git -C "$R" rev-parse HEAD)"
expect "the good lines, then the cut line as it was" "$(git -C "$ORIGIN" show main:.windycivi/originals_too_big.jsonl | cut -c1-60 | tr '\n' '|')" \
  "$(line hr1 a 2027-01-01T00:00:00Z | cut -c1-60)|$(line hr3 c 2027-01-04T00:00:00Z | cut -c1-60)|{\"bill\": \"cut|"
# (the other clone's own commit has the marker, so marker_commits counts it; the run's doesn't, as just checked)

echo ".windycivi/errors/originals_not_kept.json, changed on both sides: merged against the base"
setup too-big-errors
mkdir -p "$D/seed/.windycivi/errors"
echo '{"hr1": {"tries": 1}, "hr2": {"tries": 1}}' > "$D/seed/.windycivi/errors/originals_not_kept.json"
seed_more "errors"
echo '{"hr2": {"tries": 1}, "hr3": {"tries": 1}}' > "$O/.windycivi/errors/originals_not_kept.json"; other_push "hr1 kept"
echo '{"hr1": {"tries": 1}, "hr2": {"tries": 2}, "hr4": {"tries": 1}}' > "$R/.windycivi/errors/originals_not_kept.json"
echo '{"motion": "run"}' >> "$R/$VLOG"
run_script
expect "exit 0" "$rc" 0
expect "hr1 stays cleared, the rest of both sides" "$(git -C "$ORIGIN" show main:.windycivi/errors/originals_not_kept.json | jq -c 'map_values(.tries)')" '{"hr2":2,"hr3":1,"hr4":1}'

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
