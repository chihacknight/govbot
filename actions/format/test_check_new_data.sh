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
expect "the held line, a notice" "$(has "$OUT" "::notice title=First load held::First load held: the scrape is still running, or it ended without its final commit (auto-save ${A1:0:7}, waiting 0 h)")" yes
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
expect "the reason line" "$(has "$OUT" "::notice title=First load held::First load held: the newest scrape isn't complete (merged-after-shrink ${M:0:7}, waiting 0 h)")" yes
echo "the same with an accepted trailer: goes ahead"
T=$(commit_data bill_d.json "$FINAL"$'\n\nScrape-Complete: yes')
run ""
expect "data-is-new=true, complete by trailer" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete") $(has "$GE" "SCRAPE_WHY=trailer")" "0 data-is-new=true yes yes"

# Dated repos: dc <repo> <epoch> <message> [file]: commit at that time, touching _data/fl/<file> if given,
# else .windycivi/warning_history.json only (a refused night's final commit)
dc() {
  local r="$1" t="$2" m="$3" f="${4:-}"
  if [ -n "$f" ]; then mkdir -p "$r/_data/fl"; echo "{\"n\": \"$f$t\"}" > "$r/_data/fl/$f"
  else mkdir -p "$r/.windycivi"; echo "$t" > "$r/.windycivi/warning_history.json"; fi
  git -C "$r" add -A; GIT_COMMITTER_DATE="@$t +0000" GIT_AUTHOR_DATE="@$t +0000" git -C "$r" commit -q -m "$m"
  git -C "$r" rev-parse HEAD
}
quiet() {  # <repo> <count> <first epoch>: that many refused nights' final commits on main, an hour apart, touching
  # only .windycivi/warning_history.json; in one fast-import, so hundreds take no time (the worktree isn't updated)
  local r="$1" n="$2" t="$3" i
  { for i in $(seq 1 "$n"); do
      printf 'commit refs/heads/main\ncommitter t <t@t> %s +0000\ndata <<MSG\n%s\nMSG\n' $((t + (i - 1) * H)) "$FINAL"
      [ "$i" = 1 ] && printf 'from %s\n' "$(git -C "$r" rev-parse HEAD)"
      printf 'M 644 inline .windycivi/warning_history.json\ndata <<TXT\n%s\nTXT\n\n' "$i"
    done; } | git -C "$r" fast-import --quiet
}
newrepo() { rm -rf "$1"; git init -q -b main "$1"; echo x > "$1/README.md"; git -C "$1" add -A; git -C "$1" commit -q -m "Initial files from jurisdictions.yml"; }
H=3600; T0=1800000000

echo "Scenario A: a first scrape writes auto-saves, then fails (no final commit): held up to 48 h, then red"
S="$TMP/scenA"; newrepo "$S"
dc "$S" $T0 "$AUTOSAVE" a.json >/dev/null; LA=$(dc "$S" $((T0 + H)) "$AUTOSAVE" b.json)
run "" NOW_EPOCH=$((T0 + 47 * H))
expect "47 h: held, green" "$RC $GO" "0 data-is-new=false"
expect "47 h: the notice counts from the first auto-save" "$(has "$OUT" "::notice title=First load held::First load held: the scrape is still running, or it ended without its final commit (auto-save ${LA:0:7}, waiting 47 h)")" yes
expect "47 h: summary says when it goes red" "$(has "$GS" "red after 48 h")" yes
run "" NOW_EPOCH=$((T0 + 49 * H))
expect "49 h: red, nothing loaded" "$RC $GO" "1 data-is-new=false"
expect "49 h: the error" "$(has "$OUT" "::error title=First load waiting::First load waiting more than 48 h for a complete scrape (auto-save ${LA:0:7}, waiting 49 h). Nothing loaded: check the scraper repo's runs; start one if none is running.")" yes
expect "49 h: nothing marked processed" "$(has "$GE" "SCRAPER_DATA_SHA=")" no
expect "49 h: summary" "$(has "$GS" "First load waiting more than 48 h")" yes
run "" NOW_EPOCH=$((T0 + 49 * H)) FORCE_UPDATE=true
expect "49 h, forced by hand: loads the partial scrape, with the warning" "$RC $GO $(has "$OUT" "title=Partial first load")" "0 data-is-new=true yes"
dc "$S" $((T0 + 50 * H)) "$FINAL" c.json >/dev/null
run "" NOW_EPOCH=$((T0 + 50 * H))
expect "a complete scrape later: loads, complete" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete")" "0 data-is-new=true yes"

echo "Scenario B: night 1 complete but its format went red (no marker); every night since refused (nv-84 01-01)"
S="$TMP/scenB"; newrepo "$S"
dc "$S" $T0 "$FINAL" a.json >/dev/null
N2=$((T0 + 24 * H)); dc "$S" $N2 "$AUTOSAVE" b.json >/dev/null; dc "$S" $((N2 + 2 * H)) "$FINAL" >/dev/null
N3=$((T0 + 48 * H)); dc "$S" $N3 "$AUTOSAVE" c.json >/dev/null; LB=$(dc "$S" $((N3 + H)) "$AUTOSAVE" d.json)
dc "$S" $((N3 + 2 * H)) "$FINAL" >/dev/null
run "" NOW_EPOCH=$((N3 + 3 * H))
expect "the newest _data commit is night 3's auto-save; waiting since night 2's: 27 h, held" \
  "$RC $GO $(has "$OUT" "auto-save ${LB:0:7}, waiting 27 h")" "0 data-is-new=false yes"
run "" NOW_EPOCH=$((N2 + 48 * H))
expect "48 h after night 2's first auto-save: red" "$RC $GO" "1 data-is-new=false"

echo "the clone's shallow edge: a short clone sees only recent auto-saves, fetches 50 h and finds the real wait"
NOWR=$(date +%s); S="$TMP/scenC"; newrepo "$S"
dc "$S" $((NOWR - 60 * H)) "$FINAL" a.json >/dev/null
dc "$S" $((NOWR - 49 * H)) "$AUTOSAVE" b.json >/dev/null
for i in 30 20 10 3 2; do dc "$S" $((NOWR - i * H)) "$AUTOSAVE" "n$i.json" >/dev/null; done
git clone -q --depth 2 "file://$S" "$TMP/scenC-clone" 2>/dev/null; S="$TMP/scenC-clone"
expect "the clone is shallow" "$(git -C "$S" rev-parse --is-shallow-repository)" true
run ""
expect "red: waiting 49 h, seen only after the fetch" "$RC $GO $(has "$OUT" "Fetching the last 50 h") $(has "$OUT" "waiting 49 h")" "1 data-is-new=false yes yes"

echo "the shallow edge, but the fetch fails (no remote): measures what it has, and says it may be under-counted"
rm -rf "$S"; git clone -q --depth 2 "file://$TMP/scenC" "$S" 2>/dev/null; git -C "$S" remote set-url origin "file://$TMP/nowhere"
run ""
expect "held (sees 3 h), with the warning" "$RC $GO $(has "$OUT" "waiting 3 h") $(has "$OUT" "⚠️ Couldn't fetch older scraper history")" "0 data-is-new=false yes yes"

echo "the newest _data commit is the clone's edge (Sartaj, nit 3: an auto-save, then 20 refused nights)"
S="$TMP/scenF"; newrepo "$S"
dc "$S" $((NOWR - 30 * H)) "$FINAL" a.json >/dev/null
FA=$(dc "$S" $((NOWR - 25 * H)) "$AUTOSAVE" b.json)
quiet "$S" 20 $((NOWR - 24 * H))
git clone -q --depth 20 "file://$S" "$TMP/scenF-clone" 2>/dev/null; S="$TMP/scenF-clone"
expect "the clone's _data log shows only its edge commit" "$(git -C "$S" log --format=%s -- _data/fl | wc -l | tr -d ' ') $(git -C "$S" log -1 --format=%s -- _data/fl)" "1 $FINAL"
run ""
expect "fetches more, finds the auto-save, holds" "$RC $GO $(has "$OUT" "at the clone's shallow edge: fetching 200 more") $(has "$OUT" "auto-save ${FA:0:7}, waiting 25 h")" "0 data-is-new=false yes yes"
run "$FA"
expect "formatted before at that auto-save: unchanged (it used to read as new every night)" "$RC $GO" "0 data-is-new=false"
rm -rf "$S"; git clone -q --depth 20 "file://$TMP/scenF" "$S" 2>/dev/null; git -C "$S" remote set-url origin "file://$TMP/nowhere"
run ""
expect "the fetch fails: partial (shallow-edge), held, says so" "$RC $GO $(has "$OUT" "treated as partial") $(has "$OUT" "shallow-edge")" "0 data-is-new=false yes yes"
run "0000000000000000000000000000000000000000"
expect "  and a later load goes ahead marked partial" "$RC $GO $(has "$GE" "SCRAPE_WHY=shallow-edge")" "0 data-is-new=true yes"

echo "still at the edge after 200 more (a repo quiet for 230 commits): fetches the whole history once"
S="$TMP/scenG"; newrepo "$S"
dc "$S" $((NOWR - 310 * H)) "$FINAL" a.json >/dev/null  # an older a.json: a blob only the history holds
GD=$(dc "$S" $((NOWR - 300 * H)) "$FINAL" a.json)
quiet "$S" 230 $((NOWR - 230 * H))
git -C "$S" config uploadpack.allowFilter true  # as GitHub: the blob filter is honoured
git clone -q --depth 20 "file://$S" "$TMP/scenG-clone" 2>/dev/null; S="$TMP/scenG-clone"
run "$GD"
expect "finds the real data commit: unchanged (not a nightly partial re-format)" \
  "$RC $GO $(has "$OUT" "fetching the whole history") $(has "$OUT" "Scraper data SHA: ${GD:0:8}")" "0 data-is-new=false yes yes"
expect "the clone is whole now" "$(git -C "$S" rev-parse --is-shallow-repository)" false
expect "and a partial clone: the old a.json wasn't fetched (listed as missing, without fetching it)" \
  "$(git -C "$S" config remote.origin.promisor) $(git -C "$S" rev-list --objects --missing=print "$GD~1" | grep -c '^?')" "true 1"

echo "the deepen works, the whole-history fetch fails: partial (shallow-edge), like a failed deepen"
UP="$TMP/upload-pack-once"; printf '#!/bin/sh\n[ -e "%s.used" ] && exit 1\ntouch "%s.used"\nexec git-upload-pack "$@"\n' "$UP" "$UP" > "$UP"; chmod +x "$UP"
rm -rf "$S"; git clone -q --depth 20 "file://$TMP/scenG" "$S" 2>/dev/null; git -C "$S" config remote.origin.uploadpack "$UP"
run "$GD"
expect "one fetch, then the failure said, then partial" \
  "$RC $GO $(has "$OUT" "Couldn't fetch the whole scraper history") $(has "$GE" "SCRAPE_WHY=shallow-edge")" "0 data-is-new=true yes yes"

echo "a first load at the edge, 48 h or more old, the fetch failing: red, and the advice is force-update, not a scrape"
S="$TMP/scenH"; newrepo "$S"
dc "$S" $((NOWR - 100 * H)) "$AUTOSAVE" a.json >/dev/null
quiet "$S" 25 $((NOWR - 90 * H))
git clone -q --depth 20 "file://$S" "$TMP/scenH-clone" 2>/dev/null; S="$TMP/scenH-clone"; git -C "$S" remote set-url origin "file://$TMP/nowhere"
run ""
expect "red, nothing loaded" "$RC $GO" "1 data-is-new=false"
expect "the same title, shallow-edge, force-update" "$(has "$OUT" "::error title=First load waiting::First load waiting more than 48 h for a complete scrape (shallow-edge ") $(has "$OUT" "run it with force-update to load it as it is.") $(has "$OUT" "start one if none is running")" "yes yes no"

echo "N1: a final commit that changes nothing in _data still says Scrape-Complete: yes"
S="$TMP/scenD"; newrepo "$S"
dc "$S" $T0 "$AUTOSAVE" a.json >/dev/null; dc "$S" $((T0 + H)) "$FINAL"$'\n\nScrape-Complete: yes' >/dev/null
run "" NOW_EPOCH=$((T0 + 2 * H))
expect "first load goes ahead, complete by the later trailer" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete") $(has "$GE" "SCRAPE_WHY=trailer-after")" "0 data-is-new=true yes yes"
S="$TMP/scenE"; newrepo "$S"
dc "$S" $T0 "$FINAL" a.json >/dev/null; dc "$S" $((T0 + 24 * H)) "$FINAL"$'\n\nScrape-Complete: no' >/dev/null
run "" NOW_EPOCH=$((T0 + 25 * H))
expect "a later refused night (no) doesn't undo complete data" "$RC $GO $(has "$GE" "SCRAPE_KIND=complete")" "0 data-is-new=true yes"

echo "the clone step's no-data check (no_scraper_data.sh) and the one 'never formatted' rule (marker.sh)"
nsd() {  # <marker contents, or "-" for no file> -> $NSD = "<rc> <SCRAPER_NO_DATA written?>", $NOUT = stdout+stderr
  local d rc; d="$(mktemp -d "$TMP/nsd.XXXX")"; mkdir -p "$d/.windycivi"
  [ "$1" = - ] || printf '%s' "$1" > "$d/.windycivi/last-processed-sha"
  NOUT="$(GITHUB_ENV="$d/env" bash "$HERE/no_scraper_data.sh" "$d/.windycivi/last-processed-sha" "No scraped data found in _data/fl" 2>&1)"; rc=$?
  NSD="$rc $(has "$(cat "$d/env" 2>/dev/null)" "SCRAPER_NO_DATA=true")"
}
nsd -; expect "no marker: green, SCRAPER_NO_DATA, one clean line" "$NSD | $NOUT" "0 yes | ℹ️ No scraped data found in _data/fl yet, and this repo has never been formatted: nothing to format."
nsd ""; expect "an empty marker: the same" "$NSD" "0 yes"
nsd $'\n'; expect "a marker of just a newline: the same (the two checks used to differ)" "$NSD" "0 yes"
nsd "abc123"$'\n'; expect "a marker with a sha: red, as before, and says what's missing" "$NSD | $NOUT" "1 no | ❌ No scraped data found in _data/fl"
S="$TMP/scenA"
d="$(mktemp -d "$TMP/nl.XXXX")"; printf '\n' > "$d/m"
(cd "$d" && env STATE=fl SCRAPER_DIR="$S" MARKER_FILE="$d/m" GITHUB_OUTPUT="$d/out" NOW_EPOCH=$((T0 + 49 * H)) bash "$SCRIPT") >/dev/null 2>&1
expect "check_new_data.sh reads a newline-only marker as never formatted too" "$(cat "$d/out")" "data-is-new=true"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
