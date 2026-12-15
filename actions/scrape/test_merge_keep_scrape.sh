#!/usr/bin/env bash
# Offline test for merge_keep_scrape.sh: real git repos, an origin and a second clone that
# pushes while "the run" scrapes. Run: bash actions/scrape/test_merge_keep_scrape.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT
fails=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

# origin: two bills and the run history; "run" clones it, then "other" pushes during the run.
setup() {  # <name> -> $R (the run's clone)
  local d="$TMP/$1"; mkdir -p "$d"
  git init -q --bare -b main "$d/origin.git"
  git clone -q "$d/origin.git" "$d/seed" 2>/dev/null
  mkdir -p "$d/seed/_data/oh" "$d/seed/.windycivi" "$d/seed/.github"
  body > "$d/seed/_data/oh/bill_a.json"
  echo '{"identifier": "SR 352", "title": "v1"}' > "$d/seed/_data/oh/bill_b.json"
  echo '{}' > "$d/seed/.windycivi/warning_history.json"
  echo 'on: push' > "$d/seed/.github/scrape.yml"
  git -C "$d/seed" add -A && git -C "$d/seed" commit -q -m seed && git -C "$d/seed" push -q origin HEAD:main 2>/dev/null
  git clone -q "$d/origin.git" "$d/run" 2>/dev/null
  git clone -q "$d/origin.git" "$d/other" 2>/dev/null
  R="$d/run"; O="$d/other"
}
data_conflict() {  # the other side edits bill_a and bill_b; the run edits bill_a and drops bill_b
  echo '{"identifier": "SR 309", "title": "manual load"}' > "$O/_data/oh/bill_a.json"
  echo '{"identifier": "SR 352", "title": "manual load"}' > "$O/_data/oh/bill_b.json"
  echo 'on: [push, schedule]' > "$O/.github/scrape.yml"
  git -C "$O" commit -qam "manual load" && git -C "$O" push -q origin HEAD:main 2>/dev/null
  echo '{"identifier": "SR 309", "title": "scraped"}' > "$R/_data/oh/bill_a.json"
  git -C "$R" rm -q _data/oh/bill_b.json
  echo '{"identifier": "SR 400", "title": "scraped"}' > "$R/_data/oh/bill_c.json"
  git -C "$R" add -A && git -C "$R" commit -q -m "Scrape data for oh"
}
rename_conflict() {  # OH 07-21: each side re-scraped bill_a under its own fresh UUID
  git -C "$O" rm -q _data/oh/bill_a.json; body "other run" > "$O/_data/oh/bill_o1.json"
  git -C "$O" add -A && git -C "$O" commit -qm "other run" && git -C "$O" push -q origin HEAD:main 2>/dev/null
  git -C "$R" rm -q _data/oh/bill_a.json; body "this run" > "$R/_data/oh/bill_r1.json"
  git -C "$R" add -A && git -C "$R" commit -qm "Scrape data for oh"
}
new_uuids() {  # the same, but each side changed the bill too much for git to call it a rename
  git -C "$O" rm -q _data/oh/bill_a.json; echo '{"identifier": "SR 309", "by": "other"}' > "$O/_data/oh/bill_o1.json"
  git -C "$O" add -A && git -C "$O" commit -qm "other run" && git -C "$O" push -q origin HEAD:main 2>/dev/null
  git -C "$R" rm -q _data/oh/bill_a.json; echo '{"identifier": "SR 309", "by": "run"}' > "$R/_data/oh/bill_r1.json"
  git -C "$R" add -A && git -C "$R" commit -qm "Scrape data for oh"
}
old_fallback() {  # action.yml's resolution before this change
  ( cd "$1"
    git pull -q --no-rebase --no-edit origin main >/dev/null 2>&1 || {
      git checkout --ours "_data/oh/" 2>/dev/null || true
      git add "_data/oh/"
      git commit -q --no-edit -m "🔄 Auto-merge: kept scraped data" >/dev/null 2>&1 || true
    } )
}
body() {  # a bill's JSON, long enough for rename detection; $1 changes one line
  echo '{'; echo '  "identifier": "SR 309",'
  for i in $(seq 1 30); do echo "  \"action_$i\": \"Referred to committee $i\","; done
  echo "  \"updated\": \"${1:-seed}\""; echo '}'
}
markers() { git -C "$1" grep -l -E '^(<{7,}|>{7,}) ' HEAD -- _data 2>/dev/null | wc -l | tr -d ' '; }

echo "the old fallback commits conflict markers (OH 2026-07-21: a rename on both sides)"
setup old; rename_conflict; old_fallback "$R"
expect "markers committed (the bug this replaces)" "$([ "$(markers "$R")" -gt 0 ] && echo yes || echo no)" yes

echo "the same rename on both sides, with the helper"
setup rename; rename_conflict
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "no markers" "$(markers "$R")" 0
expect "the run's files, only" "$(git -C "$R" ls-tree --name-only HEAD _data/oh/ | tr '\n' ' ')" "_data/oh/bill_b.json _data/oh/bill_r1.json "

echo "new UUIDs on both sides, no rename seen: a clean merge keeps both copies of the bill..."
setup dup; new_uuids
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 0 (auto-save: partial data, keeps what merges)" "$rc" 0
expect "both copies" "$(git -C "$R" ls-tree --name-only HEAD _data/oh/ | wc -l | tr -d ' ')" 3
echo "...unless exact (the final commit: the run's _data is the whole scrape)"
setup dup-exact; new_uuids
echo 'on: [push, schedule]' > "$O/.github/scrape.yml"; git -C "$O" commit -qam template && git -C "$O" push -q origin HEAD:main 2>/dev/null
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main exact >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "one copy, the run's" "$(git -C "$R" ls-tree --name-only HEAD _data/oh/ | tr '\n' ' ')" "_data/oh/bill_b.json _data/oh/bill_r1.json "
expect "the template change still merged" "$(git -C "$R" show HEAD:.github/scrape.yml)" "on: [push, schedule]"
expect "a merge commit" "$(git -C "$R" rev-list --parents -n1 HEAD | wc -w | tr -d ' ')" 3

echo "a run that saved nothing (shrink, quiet session, failure): a load pushed meanwhile survives"
# action.yml passes exact only when scrape.sh replaced _data (SCRAPE_REPLACED_DATA); here the
# run's commit is only its warning history, as on such a night.
setup quiet
echo '{"identifier": "SR 500", "title": "manual load"}' > "$O/_data/oh/bill_m.json"
git -C "$O" add -A && git -C "$O" commit -qm "manual load" && git -C "$O" push -q origin HEAD:main 2>/dev/null
echo '{"2026-12-15": {}}' > "$R/.windycivi/warning_history.json"; git -C "$R" commit -qam "history only"
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main "" >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "the manual load is kept" "$(git -C "$R" show HEAD:_data/oh/bill_m.json 2>/dev/null)" '{"identifier": "SR 500", "title": "manual load"}'

echo "an old file with markers already on the branch doesn't stop every merge"
setup oldmarks
printf '<<<<<<<< HEAD:_data/oh/x.json\n{}\n========\n{}\n>>>>>>>> abc:_data/oh/y.json\n' > "$O/_data/oh/bill_old.json"
git -C "$O" add -A && git -C "$O" commit -qm "old damage" && git -C "$O" push -q origin HEAD:main 2>/dev/null
git -C "$R" pull -q --no-rebase --no-edit origin main >/dev/null 2>&1
git -C "$O" pull -q --no-rebase origin main >/dev/null 2>&1
echo 'on: [push, schedule]' > "$O/.github/scrape.yml"; git -C "$O" commit -qam template && git -C "$O" push -q origin HEAD:main 2>/dev/null
echo '{"identifier": "SR 400"}' > "$R/_data/oh/bill_c.json"; git -C "$R" add -A && git -C "$R" commit -qm run
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "merged" "$(git -C "$R" show HEAD:.github/scrape.yml)" "on: [push, schedule]"

echo "nothing new on origin"
setup none; echo x > "$R/_data/oh/bill_c.json"; git -C "$R" add -A && git -C "$R" commit -qm run
before=$(git -C "$R" rev-parse HEAD)
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main exact >/dev/null 2>&1); rc=$?
expect "exit 0, commit untouched" "$rc $(git -C "$R" rev-parse HEAD)" "0 $before"

echo "a conflict in _data keeps exactly this run's files"
setup keep; data_conflict
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "no markers" "$(markers "$R")" 0
expect "the run's files, only" "$(git -C "$R" ls-tree --name-only HEAD _data/oh/ | tr '\n' ' ')" "_data/oh/bill_a.json _data/oh/bill_c.json "
expect "the run's content" "$(git -C "$R" show HEAD:_data/oh/bill_a.json)" '{"identifier": "SR 309", "title": "scraped"}'
expect "the other side's change elsewhere is kept" "$(git -C "$R" show HEAD:.github/scrape.yml)" "on: [push, schedule]"
expect "a merge commit (both parents)" "$(git -C "$R" rev-list --parents -n1 HEAD | wc -w | tr -d ' ')" 3
expect "nothing left unmerged" "$(git -C "$R" diff --name-only --diff-filter=U | wc -l | tr -d ' ')" 0

echo "a conflict outside _data is left for a person"
setup outside
echo '{"2026-12-14": {}}' > "$O/.windycivi/warning_history.json"
git -C "$O" commit -qam other && git -C "$O" push -q origin HEAD:main 2>/dev/null
echo '{"2026-12-15": {}}' > "$R/.windycivi/warning_history.json"
git -C "$R" commit -qam run
before=$(git -C "$R" rev-parse HEAD)
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 1" "$rc" 1
expect "merge aborted, the run's commit untouched" "$(git -C "$R" rev-parse HEAD)" "$before"
expect "no merge in progress" "$(git -C "$R" rev-parse -q --verify MERGE_HEAD >/dev/null && echo merging || echo clean)" clean

echo "no conflict: an ordinary merge"
setup plain
echo 'on: [push, schedule]' > "$O/.github/scrape.yml"
git -C "$O" commit -qam other && git -C "$O" push -q origin HEAD:main 2>/dev/null
echo '{"identifier": "SR 400"}' > "$R/_data/oh/bill_c.json"; git -C "$R" add -A && git -C "$R" commit -qm run
(cd "$R" && bash "$HERE/merge_keep_scrape.sh" oh main >/dev/null 2>&1); rc=$?
expect "exit 0" "$rc" 0
expect "both changes" "$(git -C "$R" show HEAD:.github/scrape.yml) $(git -C "$R" ls-tree --name-only HEAD _data/oh/ | wc -l | tr -d ' ')" "on: [push, schedule] 3"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
