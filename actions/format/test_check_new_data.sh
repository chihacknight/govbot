#!/usr/bin/env bash
# Offline test for check_new_data.sh: a scraper repo's commit history (auto-saves, the final scrape commit, a
# template commit and an auto-merge on top), a data repo's last-processed-sha, and what the step decides.
# Run: bash actions/format/test_check_new_data.sh   (KEEP_TMP=1 keeps the repos)
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$HERE/check_new_data.sh"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT
fails=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
AUTOSAVE="🔄 Auto-save in-progress scrape for fl - 2027-01-01T19:09:43Z"
FINAL="🕷️ Scrape data for fl - 2027-01-02 02:10:00 UTC"

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

S="$TMP/scraper"   # the scraper repo, as format's clone step leaves it
git init -q -b main "$S"
echo "on: workflow_dispatch" > "$S/README.md"; git -C "$S" add -A; git -C "$S" commit -q -m "Initial files from jurisdictions.yml"
commit_data() {  # <file> <message>: add a scraped file and commit it; prints the new sha
  mkdir -p "$S/_data/fl"; echo "{\"n\": \"$1\"}" > "$S/_data/fl/$1"
  git -C "$S" add -A; git -C "$S" commit -q -m "$2"; git -C "$S" rev-parse HEAD
}

run() {  # <marker sha or ""> [env...] -> $OUT (stdout), $GO ($GITHUB_OUTPUT), $GE ($GITHUB_ENV), $GS (summary), $RC
  local marker="$1"; shift
  local d; d="$(mktemp -d "$TMP/run.XXXX")"
  mkdir -p "$d/.windycivi"; [ -n "$marker" ] && echo "$marker" > "$d/.windycivi/last-processed-sha"
  : > "$d/out"; : > "$d/env"; : > "$d/sum"
  (cd "$d" && env STATE=fl SCRAPER_DIR="$S" MARKER_FILE="$d/.windycivi/last-processed-sha" \
      GITHUB_OUTPUT="$d/out" GITHUB_ENV="$d/env" GITHUB_STEP_SUMMARY="$d/sum" "$@" bash "$SCRIPT") > "$d/stdout" 2>&1
  RC=$?; OUT="$(cat "$d/stdout")"; GO="$(cat "$d/out")"; GE="$(cat "$d/env")"; GS="$(cat "$d/sum")"
}
has() { case "$1" in *"$2"*) echo yes ;; *) echo no ;; esac; }

echo "a new repo, its scraper repo has no data yet:"
run "" SCRAPER_NO_DATA=true
expect "green, nothing to format" "$RC $GO" "0 data-is-new=false"
expect "says so" "$(has "$OUT" "No scraped data for fl yet")" yes

echo "the scraper repo has no commit touching _data/fl (unchanged behaviour: proceed):"
run ""
expect "data-is-new=true" "$RC $GO" "0 data-is-new=true"

A1=$(commit_data bill_a.json "$AUTOSAVE")
echo "a new repo's first load would be an auto-save (fl-2025, 01-01): held"
run ""
expect "green, data-is-new=false" "$RC $GO" "0 data-is-new=false"
expect "the held line" "$(has "$OUT" "ℹ️ First load held: scrape still running (auto-save ${A1:0:7})")" yes
expect "in the summary too" "$(has "$GS" "First load held")" yes
expect "no SCRAPER_DATA_SHA exported (nothing marked processed)" "$(has "$GE" "SCRAPER_DATA_SHA=")" no

echo "a template commit and an auto-merge on top don't hide the auto-save:"
echo "# updated" >> "$S/README.md"; git -C "$S" add -A; git -C "$S" commit -q -m "Update workflows from jurisdictions.yml"
git -C "$S" checkout -q -b side HEAD~1; echo x > "$S/other.txt"; git -C "$S" add -A; git -C "$S" commit -q -m side
git -C "$S" checkout -q main; git -C "$S" merge -q --no-edit -m "🔄 Auto-merge: kept scraped data" side
run ""
expect "still held" "$RC $GO $(has "$OUT" "auto-save ${A1:0:7}")" "0 data-is-new=false yes"

echo "forced anyway: goes ahead, with a warning"
run "" FORCE_UPDATE=true
expect "data-is-new=true" "$RC $GO" "0 data-is-new=true"
expect "the partial-first-load warning" "$(has "$OUT" "::warning title=Partial first load::")" yes
expect "kind exported" "$(has "$GE" "SCRAPE_KIND=partial")" yes

echo "a repo that has data, tonight's newest commit an auto-save: formatted, marked partial"
run "0000000000000000000000000000000000000000"
expect "data-is-new=true" "$RC $GO" "0 data-is-new=true"
expect "the partial-scrape warning" "$(has "$OUT" "::warning title=Partial scrape::")" yes
expect "exports" "$(has "$GE" "SCRAPER_DATA_SHA=$A1") $(has "$GE" "SCRAPE_KIND=partial") $(has "$GE" "SCRAPE_COMMITTED_AT=")" "yes yes yes"
expect "summary line" "$(has "$GS" "Partial scrape")" yes

echo "the same auto-save already processed: unchanged"
run "$A1"
expect "data-is-new=false, unchanged line" "$RC $GO $(has "$OUT" "Scraper data unchanged")" "0 data-is-new=false yes"

F=$(commit_data bill_b.json "$FINAL")
echo "the scrape's final commit: a held first load goes ahead"
run ""
expect "data-is-new=true" "$RC $GO" "0 data-is-new=true"
expect "kind complete, no warning" "$(has "$GE" "SCRAPE_KIND=complete") $(has "$OUT" "::warning")" "yes no"
expect "the final sha exported" "$(has "$GE" "SCRAPER_DATA_SHA=$F")" yes
expect "first_seen still exported" "$(has "$GE" "OSDF_FIRST_SEEN=")" yes

echo "the final commit after an earlier auto-save load: new, complete"
run "$A1"
expect "data-is-new=true, complete" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete")" "0 data-is-new=true yes"

echo "the final commit already processed: unchanged"
run "$F"
expect "data-is-new=false" "$RC $GO" "0 data-is-new=false"

echo "scrape_complete.sh: the rule"
source "$HERE/scrape_complete.sh"
K="$TMP/kinds"; git init -q -b main "$K"
kc() {  # <message>: an empty commit with that message; prints its sha
  git -C "$K" commit -q --allow-empty -m "$1"; git -C "$K" rev-parse HEAD
}
expect "an auto-save" "$(scrape_complete "$K" "$(kc "$AUTOSAVE")")" "no auto-save"
expect "a final commit, no trailer" "$(scrape_complete "$K" "$(kc "$FINAL")")" "yes subject"
expect "a refused night's final commit with the trailer" \
  "$(scrape_complete "$K" "$(kc "$FINAL"$'\n\nScrape-Complete: no')")" "no trailer"
expect "an accepted one" "$(scrape_complete "$K" "$(kc "$FINAL"$'\n\nScrape-Complete: yes')")" "yes trailer"
expect "the trailer decides over the subject (case-insensitive)" \
  "$(scrape_complete "$K" "$(kc "$AUTOSAVE"$'\n\nscrape-complete: YES')")" "yes trailer"
expect "merged after a shrink" "$(scrape_complete "$K" "$(kc "🧩 Merged scrape data for nv after shrink")")" "no merged-after-shrink"
expect "an older, other subject" "$(scrape_complete "$K" "$(kc "Automated scrape for nv")")" "yes subject"
kmerge() {  # <first-parent message>: a run commit, a side commit, and the auto-merge on top; prints the merge's sha
  local base; base=$(git -C "$K" rev-parse HEAD)
  git -C "$K" checkout -q -b "side$RANDOM" "$base"; git -C "$K" commit -q --allow-empty -m "Update workflows"
  local side; side=$(git -C "$K" rev-parse HEAD)
  git -C "$K" checkout -q main; git -C "$K" commit -q --allow-empty -m "$1"
  git -C "$K" merge -q --no-ff --no-edit -m "🔄 Auto-merge: kept scraped data" "$side"; git -C "$K" rev-parse HEAD
}
expect "an auto-merge over an auto-save" "$(scrape_complete "$K" "$(kmerge "$AUTOSAVE")")" "no auto-save"
expect "an auto-merge over a final commit" "$(scrape_complete "$K" "$(kmerge "$FINAL")")" "yes subject"
expect "run as a script too" "$(bash "$HERE/scrape_complete.sh" "$K" "$(kc "$AUTOSAVE")")" "no auto-save"

echo "a first load whose newest commit is merged after a shrink: held, says why"
M=$(commit_data bill_c.json "🧩 Merged scrape data for fl after shrink")
run ""
expect "held" "$RC $GO" "0 data-is-new=false"
expect "the reason line" "$(has "$OUT" "ℹ️ First load held: the newest scrape isn't complete (merged-after-shrink ${M:0:7})")" yes
echo "the same with an accepted trailer: goes ahead"
T=$(commit_data bill_d.json "$FINAL"$'\n\nScrape-Complete: yes')
run ""
expect "data-is-new=true, complete by trailer" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete") $(has "$GE" "SCRAPE_WHY=trailer")" "0 data-is-new=true yes yes"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
