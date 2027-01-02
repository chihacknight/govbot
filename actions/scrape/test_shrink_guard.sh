#!/usr/bin/env bash
# Offline test for the shrink guard (scrape.sh), the merge of every finished scrape into
# _data/<state> (merge_scrape.sh) and the Scrape-Complete trailer on every scrape commit
# (scrape.sh's auto-save, action.yml's commit step, merge_keep_scrape.sh). A fake `docker` copies a
# prepared scrape into the mounted folder, so nothing touches the network.
# Needs bash, jq, awk, tar, git. Run: bash actions/scrape/test_shrink_guard.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TMP="$(mktemp -d)"
trap '[ -n "${KEEP_TMP:-}" ] || rm -rf "$TMP"' EXIT; echo "tmp: $TMP"
fails=0
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

expect() {  # <description> <actual> <expected>
  if [ "$2" = "$3" ]; then echo "  ✓ $1"; else echo "  ✗ $1: got [$2], want [$3]"; fails=$((fails + 1)); fi
}

# File names like the scraper's: <kind>_<version-1 UUID>.json. Scrape <n>'s files share the
# UUID's last two fields (clock sequence and node), as one scraper process's do, and their times
# sort after scrape <n-1>'s.
AWK_NAME='function name(kind, n, i,   t) {
  t = sprintf("1f1%04d%08d", n, i)
  return sprintf("%s_%s-%s-1%s-%04x-%012x.json", kind, substr(t, 8, 8), substr(t, 4, 4), substr(t, 1, 3), n, n)
}'
name() { awk -v k="$1" -v n="$2" -v i="$3" "$AWK_NAME"' BEGIN { print name(k, n, i) }'; }
bills() {  # <dir> <prefix> <from> <to> <scrape n> -> bills "<prefix> <from>".."<prefix> <to>"
  mkdir -p "$1"
  awk -v d="$1" -v p="$2" -v a="$3" -v b="$4" -v n="$5" "$AWK_NAME"' BEGIN {
    for (i = a; i <= b; i++) {
      f = d "/" name("bill", n, i)
      printf "{\"identifier\": \"%s %d\", \"legislative_session\": \"2025\", \"title\": \"scrape %d\"}\n", p, i, n > f
      close(f)
    } }'
}
bill() { bills "$1" "${2% *}" "${2##* }" "${2##* }" "$3"; }   # <dir> "<HB 7>" <scrape n>
vote() {  # <dir> <bill identifier> <scrape n> <file i> <motion>
  mkdir -p "$1"
  printf '{"bill_identifier": "%s", "legislative_session": "2025", "motion_text": "%s", "bill": "~{\\"identifier\\": \\"%s\\"}"}\n' \
    "$2" "$5" "$2" > "$1/$(name vote_event "$3" "$4")"
}
org() { mkdir -p "$1"; echo '{"name": "House"}' > "$1/$(name organization "$2" "$3")"; }
bills_in() {  # <dir> -> "<identifier> <scrape>" per bill file, sorted
  for f in "$1"/bill_*.json; do
    [ -e "$f" ] || continue
    jq -r '"\(.identifier) \(.title | ltrimstr("scrape "))"' "$f" 2>/dev/null || echo "? ?"
  done | sort | tr '\n' ';'
}
votes_in() {  # <dir> -> "<bill> <motion>" per vote file, sorted
  for f in "$1"/vote_event_*.json; do [ -e "$f" ] && jq -r '"\(.bill_identifier) \(.motion_text)"' "$f"; done | sort | tr '\n' ';'
}
count() { find "$1" -maxdepth 1 -name "$2" 2>/dev/null | wc -l | tr -d ' '; }
distinct() { for f in "$1"/bill_*.json; do jq -r .identifier "$f"; done 2>/dev/null | sort -u | wc -l | tr -d ' '; }

# ---------------------------------------------------------------------------------------------
M="$HERE/merge_scrape.sh"
pile() {  # <dir>: HB 1, HB 2 in scrapes 1-3; HB 3 once; votes; organizations; a jurisdiction; a bad file
  local D="$1" n
  for n in 1 2 3; do bill "$D" "HB 1" "$n"; bill "$D" "HB 2" "$n"; org "$D" "$n" 1; done
  bill "$D" "HB 3" 1
  vote "$D" "HB 1" 1 1 "Passage"; vote "$D" "HB 1" 2 1 "Passage"
  vote "$D" "HB 2" 1 2 "Passage"; vote "$D" "HB 2" 2 2 "Passage"; vote "$D" "HB 2" 2 3 "Passage"
  vote "$D" "HB 3" 1 4 "Passage"
  echo '{"name": "old"}' > "$D/jurisdiction_ocd-jurisdiction-country:us-state:ma-government.json"
  echo '{"identifier": ' > "$D/bill_truncated.json"
}
fresh1() {  # <dir>: HB 1 and HB 4 from scrape 9, a vote for HB 1, an organization, the jurisdiction
  bill "$1" "HB 1" 9; bill "$1" "HB 4" 9; org "$1" 9 1
  vote "$1" "HB 1" 9 1 "Third reading"
  echo '{"name": "fresh"}' > "$1/jurisdiction_ocd-jurisdiction-country:us-state:ma-government.json"
}

echo "merge_scrape.sh, held: several old copies per bill, plus votes, come out one copy per bill"
D="$TMP/m1/data"; F="$TMP/m1/fresh"; pile "$D"; fresh1 "$F"
OUT="$(bash "$M" held "$F" "$D" "" "" "$TMP/m1/streaks" 2>&1)"; RC=$?
expect "exit 0" "$RC" 0
expect "one file per bill: HB 1 fresh, HB 2 its newest old copy, HB 3 its only copy, HB 4 new" \
  "$(bills_in "$D")" "? ?;HB 1 9;HB 2 3;HB 3 1;HB 4 9;"
expect "the unreadable file is kept" "$(count "$D" bill_truncated.json)" 1
expect "kept copies keep their original (dated) names" "$(ls "$D" | grep -c -F -e "$(name bill 3 2)" -e "$(name bill 1 3)")" 2
expect "votes follow their bill: HB 1 the fresh one plus scrape 2's (held); HB 2 scrape 2's pair (its newest with votes), not scrape 1's; HB 3 its own" \
  "$(votes_in "$D")" "HB 1 Passage;HB 1 Third reading;HB 2 Passage;HB 2 Passage;HB 3 Passage;"
expect "HB 2's votes are scrape 2's files" "$(ls "$D" | grep -c -F -e "$(name vote_event 2 2)" -e "$(name vote_event 2 3)")" 2
expect "held: the older organizations stay too" "$(ls "$D" | grep -c '^organization_')" 4
expect "the jurisdiction file is the fresh one" "$(jq -r .name "$D"/jurisdiction_*.json)" fresh
expect "it says what it did" "$(echo "$OUT" | tail -1)" \
  "merged (held): 2 fresh, 2 kept from an earlier copy (0 failed to load, 0 missing 1-2 times, 0 kept on a night with unnamed failures, 2 held), 0 gone, 7 files removed"
expect "a held scrape moves no streak" "$(cat "$TMP/m1/streaks")" ""
OUT2="$(bash "$M" held "$F" "$D" "" "" "$TMP/m1/streaks" 2>&1)"
expect "the same scrape again changes nothing" "$(echo "$OUT2" | tail -1 | sed 's/.*gone, //') $(bills_in "$D")" \
  "0 files removed ? ?;HB 1 9;HB 2 3;HB 3 1;HB 4 9;"
expect "nothing to remove: no warning" "$(echo "$OUT2" | grep -c "couldn't be removed")" 0
expect "bad arguments: exit 1" "$(bash "$M" held "$TMP/none" "$D" "" "" "$TMP/x" >/dev/null 2>&1; echo $?)" 1

echo "merge_scrape.sh, accepted: the same folder, the first night (no streaks yet)"
D="$TMP/m2/data"; F="$TMP/m2/fresh"; pile "$D"; fresh1 "$F"
OUT="$(bash "$M" accepted "$F" "$D" "" "" "$TMP/m2/streaks" 2>&1)"
expect "one file per bill; HB 2 and HB 3, missing once, keep their newest copy" "$(bills_in "$D")" "? ?;HB 1 9;HB 2 3;HB 3 1;HB 4 9;"
expect "their streaks start at 1" "$(tr '\t' ' ' < "$TMP/m2/streaks" | tr '\n' ';')" "2025 HB 2 1;2025 HB 3 1;"
expect "votes: HB 1 only its fresh one (accepted); the others as on a held night" "$(votes_in "$D")" "HB 1 Third reading;HB 2 Passage;HB 2 Passage;HB 3 Passage;"
expect "only the fresh organization" "$(ls "$D" | grep '^organization_' | tr '\n' ' ')" "$(name organization 9 1) "
expect "line" "$(echo "$OUT" | tail -1)" \
  "merged (accepted): 2 fresh, 2 kept from an earlier copy (0 failed to load, 2 missing 1-2 times, 0 kept on a night with unnamed failures, 0 held), 0 gone, 11 files removed"

echo "merge_scrape.sh: a bill or vote file whose name isn't a version-1 UUID is left alone"
D="$TMP/m1b/data"; F="$TMP/m1b/fresh"
bill "$D" "HB 1" 1; bill "$F" "HB 1" 9; bill "$D" "HB 2" 1
echo '{"identifier": "HB 1", "legislative_session": "2025", "title": "v4"}' > "$D/bill_0b6d3e3a-5c1e-4f7e-9a47-1c2b3d4e5f60.json"
echo '{"identifier": "HB 2", "legislative_session": "2025", "title": "v4"}' > "$D/bill_1d6d3e3a-5c1e-4f7e-9a47-1c2b3d4e5f60.json"
bash "$M" accepted "$F" "$D" "" "" "$TMP/m1b/streaks" >/dev/null 2>&1
expect "both uuid4-named copies stay; the v1 copies follow the rules" \
  "$(ls "$D" | grep -c -e 0b6d3e3a -e 1d6d3e3a) $(bills_in "$D")" "2 HB 1 9;HB 1 v4;HB 2 1;HB 2 v4;"

echo "merge_scrape.sh: when the fresh scrape has more than 5 (clock sequence, node) pairs, no older vote is removed by scrape"
D="$TMP/m1c/data"; F="$TMP/m1c/fresh"
bill "$D" "HB 1" 1; vote "$D" "HB 1" 1 1 "Passage"; vote "$D" "HB 1" 2 1 "Passage"
for n in 11 12 13 14 15 16; do bill "$F" "HB $n" "$n"; done
bash "$M" accepted "$F" "$D" "" "" "$TMP/m1c/streaks" >/dev/null 2>&1
expect "HB 1 keeps both older votes" "$(votes_in "$D")" "HB 1 Passage;HB 1 Passage;"

echo "merge_scrape.sh, accepted: a vote whose bill is nowhere goes, unless some bill file can't be read"
for c in "plain" "unreadable" "noid"; do
  D="$TMP/m4-$c/data"; F="$TMP/m4-$c/fresh"
  bill "$D" "HB 1" 1; vote "$D" "HB 8" 1 1 "Passage"; bill "$F" "HB 1" 9
  case "$c" in
    unreadable) echo '{"identifier": ' > "$D/bill_truncated.json" ;;
    noid) echo '{"identifier": "", "legislative_session": "2025"}' > "$D/$(name bill 1 7)" ;;
  esac
  bash "$M" accepted "$F" "$D" "" "" "$TMP/m4-$c/streaks" >/dev/null 2>&1
  expect "$c: HB 8's vote" "$(votes_in "$D")" "$([ "$c" = plain ] || echo 'HB 8 Passage;')"
done

echo "merge_scrape.sh, accepted: a night with unnamed failures moves no missing count; a named failure resets the bill's"
D="$TMP/m5/data"; bills "$D" "HB" 1 3 1
printf '2025\tHB 2\t2\n2025\tHB 3\t2\n' > "$TMP/m5/s0"; F="$TMP/m5/fresh"; bill "$F" "HB 1" 9
MERGE_SCRAPE_UNNAMED=4 bash "$M" accepted "$F" "$D" "$TMP/m5/s0" "" "$TMP/m5/s1" > "$TMP/m5/out1" 2>&1
expect "unnamed night: HB 2 and HB 3 kept, their streaks stay at 2" "$(bills_in "$D" | sed -E 's/ [0-9]+;/;/g') $(cut -f2,3 "$TMP/m5/s1" | tr '\t\n' ' ;')" "HB 1;HB 2;HB 3; HB 2 2;HB 3 2;"
expect "the line counts them" "$(tail -1 "$TMP/m5/out1" | sed 's/.*(//; s/).*//')" "0 failed to load, 0 missing 1-2 times, 2 kept on a night with unnamed failures, 0 held"
printf 'HB 3\n' > "$TMP/m5/failed"
bash "$M" accepted "$F" "$D" "$TMP/m5/s1" "$TMP/m5/failed" "$TMP/m5/s2" > "$TMP/m5/out2" 2>&1
expect "every failed page named: HB 2 (3rd qualifying night) gone; HB 3 (named failure) kept, its streak reset" \
  "$(bills_in "$D" | sed -E 's/ [0-9]+;/;/g') [$(cat "$TMP/m5/s2")]" "HB 1;HB 3; []"

echo "merge_scrape.sh, accepted: missing 1, 2, then 3 times; a failed page; one that comes back"
D="$TMP/m3/data"; S="$TMP/m3/streaks"; mkdir -p "$TMP/m3"; : > "$S"
bills "$D" "HB" 1 5 1; vote "$D" "HB 5" 1 1 "Passage"
night() {  # <night n> <fresh bill numbers...> ; FAILED: identifiers whose page failed
  local n="$1" f="$TMP/m3/fresh$1" i; shift; mkdir -p "$f"
  for i in "$@"; do bill "$f" "HB $i" $((n + 1)); done
  printf '%s\n' ${FAILED:+"$FAILED"} > "$TMP/m3/failed"
  bash "$M" accepted "$f" "$D" "$S" "$TMP/m3/failed" "$S.new" > "$TMP/m3/out$n" 2>&1 && mv "$S.new" "$S"
  N_BILLS="$(bills_in "$D" | sed -E 's/ [0-9]+;/;/g')"; STREAKS="$(cut -f2,3 "$S" | tr '\t' ' ' | tr '\n' ';')"
}
# HB 3 is missing every night; HB 4's page fails every night (the log names it); HB 5 is missing
# twice, then comes back, then is missing again.
FAILED="HB 4" night 1 1 2
expect "night 1: everyone kept" "$N_BILLS" "HB 1;HB 2;HB 3;HB 4;HB 5;"
expect "night 1: streaks (HB 4's failed page doesn't count)" "$STREAKS" "HB 3 1;HB 5 1;"
FAILED="HB 4" night 2 1 2
expect "night 2: everyone kept" "$N_BILLS" "HB 1;HB 2;HB 3;HB 4;HB 5;"
expect "night 2: streaks" "$STREAKS" "HB 3 2;HB 5 2;"
FAILED="HB 4" night 3 1 2 5
expect "night 3: HB 3 (3 in a row) is gone; HB 4 (failed page) and HB 5 (back) stay" "$N_BILLS" "HB 1;HB 2;HB 4;HB 5;"
expect "night 3: HB 5's streak reset, HB 3's over" "$STREAKS" ""
expect "night 3: the line counts it as gone" "$(tail -1 "$TMP/m3/out3" | sed 's/.*held), //')" "1 gone, 4 files removed"
expect "night 3: HB 3's file is gone, no other copy left" "$(grep -c '"HB 3"' "$D"/bill_*.json | grep -vc ':0$')" 0
FAILED="HB 4" night 4 1 2
expect "night 4: HB 5 missing again starts at 1; HB 4 still kept" "$N_BILLS $STREAKS" "HB 1;HB 2;HB 4;HB 5; HB 5 1;"
expect "night 4: HB 5's vote follows its kept copy" "$(votes_in "$D")" "HB 5 Passage;"
night 5 1 2
night 6 1 2
night 7 1 2
expect "nights 5-7 without a failed page: HB 4 goes after 3, HB 5 after its 3" "$N_BILLS" "HB 1;HB 2;"
expect "and HB 5's vote with it" "$(votes_in "$D")" ""

echo "failed_pages.awk: which lines are failed pages, named or not"
cat > "$TMP/fp.log" <<'LOG'
12:00:00 INFO openstates: save bill HB 1 as bill_x.json
12:00:01 ERROR openstates: Bill HB 504 did not scrape due to the page scraping error. Skip
12:00:02 WARNING openstates: Skipping SB 836 https://www.palegis.us/legislation/bills/2025/sb836, No title found at https://x
12:00:03 WARNING fl.bills: SKIPPED BILL: HB 30 -- timeout after 3 retries
12:00:04 WARNING scrapelib: sleeping for 10 seconds before retry
12:00:04 WARNING scrapelib: got HTTPSConnectionPool(host='www.palegis.us', port=443): Read timed out. (read timeout=60) sleeping for 20 seconds before retry
12:00:05 WARNING openstates: There was an error in scraping https://www.palegis.us/legislation/bills/2025/hb504: Retry 2: Error: time data
12:00:06 WARNING openstates: Duplicate entry in 'versions' - url: https://x
12:00:07 WARNING openstates: This motion did not pertain to legislation: On the question
12:00:08 ERROR openstates: something broke
12:00:09 WARNING nv.bills.BillTabDetail: Encountered error fetching Bill Overview for Senate, skipping https://x
12:00:10 WARNING openstates: Skipping the rest of this page
12:00:11 WARNING fl.bills: SKIPPED BILL:
Traceback (most recent call last):
scrapelib.HTTPError: 500 while retrieving https://x
⚠️ scrape attempt 1 failed; sleeping 20s...
12:00:12 CRITICAL openstates: out of memory
LOG
expect "each line as it should be" "$(LC_ALL=C awk -f "$HERE/failed_pages.awk" "$TMP/fp.log" | cut -f1,2 | tr '\t' ' ' | tr '\n' ';')" \
  "named HB 504;named SB 836;named HB 30;unnamed U1 ERROR line;unnamed U2 WARNING about a failure;unnamed U3 Skipping with no id;unnamed U3 SKIPPED BILL with no id;unnamed U4 traceback;unnamed U5 exception;unnamed U6 scrape attempt failed;unnamed U1 ERROR line;"

# ---------------------------------------------------------------------------------------------
# scrape.sh with a fake docker that copies $FAKE_SRC into the mounted _data/<state> and prints
# $FAKE_LOG into the scrape log.
mkdir -p "$TMP/bin"
cat > "$TMP/bin/docker" <<'FAKE'
#!/usr/bin/env bash
case "$1" in pull|image) exit 0 ;; esac
shift
host_data=""; args=()
while [ $# -gt 0 ]; do
  case "$1" in
    -v) [ -z "$host_data" ] && host_data="${2%%:*}"; shift 2 ;;
    --dns|-e) shift 2 ;;
    *) args+=("$1"); shift ;;
  esac
done
st="${args[1]}"
mkdir -p "$host_data/$st"
[ -d "${FAKE_SRC:-}" ] && cp -R "$FAKE_SRC"/. "$host_data/$st"/
[ -n "${FAKE_LOG:-}" ] && printf '%s\n' "$FAKE_LOG"
[ -n "${FAKE_SLEEP:-}" ] && /bin/sleep "$FAKE_SLEEP"
n=$(find "$host_data/$st" -name 'bill_*.json' | wc -l | tr -d ' ')
printf '%s (scrape)\nbills scrape:\n  duration:  0:00:01\n  objects:\n    bill: %s\n' "$st" "$n"
exit "${FAKE_RUN_EXIT:-0}"
FAKE
chmod +x "$TMP/bin/docker"
# The 20 s waits between failed attempts are skipped; the auto-save's own sleeps stay real.
cat > "$TMP/bin/sleep" <<'FAKE'
#!/usr/bin/env bash
case "$1" in 20) exit 0 ;; *) exec /bin/sleep "$@" ;; esac
FAKE
chmod +x "$TMP/bin/sleep"

step() {  # <name> -> its script, as the job runs it (state ma, branch main)
  awk -v name="    - name: $1" '
    $0 == name { on = 1; next }
    on && /^    - name:/ { exit }
    on && body { sub(/^        /, ""); print }
    on && /^      run: \|/ { body = 1 }' "$HERE/action.yml" |
    sed -e 's/\${{ inputs.state }}/ma/g' -e 's/\${{ inputs.branch }}/main/g' \
        -e 's/\${{ inputs.force-update }}/false/g' -e "s#\${{ github.action_path }}#$HERE#g"
}
step "Commit and push scraped files" > "$TMP/commit.sh"
[ -s "$TMP/commit.sh" ] || { echo "✗ the commit step is missing from action.yml"; exit 1; }
step "Fail the job if the shrink guard has held 3 nights in a row" > "$TMP/holding.sh"
[ -s "$TMP/holding.sh" ] || { echo "✗ the shrink guard's red step is missing from action.yml"; exit 1; }

repo() {  # <case> [base bills | none] [folder to start from] -> OUT (a checkout with an origin)
  local d="$TMP/$1"; mkdir -p "$d"
  OUT="$d/out"; CASE="$d"; NIGHT=0
  git init -q --bare -b main "$d/origin.git"
  git init -q -b main "$OUT"; git -C "$OUT" remote add origin "$d/origin.git"
  mkdir -p "$OUT/_data/ma" "$OUT/.windycivi"
  [ -n "${3:-}" ] && cp -R "$3"/. "$OUT/_data/ma"/
  if [ -n "${2:-}" ] && [ "$2" != none ]; then
    printf '{"base": {"bills": %s, "at": "2027-01-01T00:00:00Z", "run_id": "1"}, "missing": {}}\n' "$2" > "$OUT/.windycivi/shrink_guard.json"
  fi
  git -C "$OUT" add -A && git -C "$OUT" commit -q --allow-empty -m start && git -C "$OUT" push -q origin main 2>/dev/null
}
scrape() {  # <fresh source dir>: one night in $CASE -> RC, LOG, ENVF; then the commit step
  NIGHT=$((NIGHT + 1)); local n="$CASE/night$NIGHT"; mkdir -p "$n/work"
  ENVF="$n/github_env"; : > "$ENVF"
  FAKE_SRC="$1" PATH="${EXTRA_PATH:+$EXTRA_PATH:}$TMP/bin:$PATH" SCRAPE_AUTOSAVE_INTERVAL="${AUTOSAVE:-100000}" GITHUB_ENV="$ENVF" \
    GITHUB_STEP_SUMMARY="$n/scrape_summary" \
    bash "${SCRAPE_SH:-$HERE/scrape.sh}" ma openstates/scrapers:latest "$n/work" "$OUT" '{}' main "${SESSION_ARG:-2025}" "" > "$n/log" 2>&1
  RC=$?; LOG="$(cat "$n/log")"
  grep -E '^[A-Z_]+=' "$ENVF" > "$n/env.sh"
  # As GitHub does: each KEY=value line of GITHUB_ENV, value as is (spaces included), not sourced.
  ( cd "$OUT" && while IFS= read -r kv; do export "$kv"; done < "$n/env.sh"
    env GITHUB_WORKSPACE="$OUT" GITHUB_STEP_SUMMARY="$n/step_summary" bash "$TMP/commit.sh" ) > "$n/commit.log" 2>&1
  COMMIT_RC=$?
  [ -f "$OUT/scrape-snapshot-nightly.tgz" ] && mv "$OUT/scrape-snapshot-nightly.tgz" "$n/tarball.tgz"
  true
}
guard() { echo "$LOG" | grep '^🧮 Shrink guard:' | sed 's/ (from .*)\. A scrape/. A scrape/'; }
verdict() { guard | sed 's/.*the limit is [0-9-]*: //'; }
env_of() { sed -n "s/^$1=//p" "$ENVF"; }
tip() { git -C "$CASE/origin.git" log -1 --format='%s|%(trailers:key=Scrape-Complete,valueonly)' main | sed 's/ - 20[0-9-]* [0-9:]* UTC|/|/'; }
base_now() { jq -c '.base.bills' "$OUT/.windycivi/shrink_guard.json"; }
src() { local d="$TMP/src/$1"; rm -rf "$d"; bills "$d" "HB" 1 "$2" 9; echo "$d"; }   # <name> <bills> -> HB 1..n

echo "NV 2027-01-01: 1,031 bills against the base's 1,029 is accepted, and the pile is cleared"
# The folder as it was: 1,029 bills in two scrapes' copies, and 157 BDRs renumbered since.
PILE="$TMP/pile/nv"; bills "$PILE" "HB" 1 1029 1; bills "$PILE" "HB" 1 1029 2; bills "$PILE" "BDR" 2001 2157 3
vote "$PILE" "HB 5" 1 1 "Passage"; vote "$PILE" "HB 5" 2 1 "Passage"
repo nv 1029 "$PILE"; scrape "$(src nv 1031)"
expect "guard line: the number, the base, the tolerance and the limit" "$(guard)" \
  "🧮 Shrink guard: this scrape has 1031 bills; the base (the last complete scrape that lost nothing) has 1029. A scrape may lose up to 25 bills, 2% of a big session or 10% of a small one, and at least 1: 25 here, so the limit is 1004: accepted. It lost nothing, so the base is now 1031."
expect "SCRAPE_REPLACED_DATA, no SCRAPE_MERGED_DATA" "$(env_of SCRAPE_REPLACED_DATA)/$(env_of SCRAPE_MERGED_DATA)" "true/"
expect "failure type" "$(jq -r .failure_type "$OUT/scrape-summary.json")" NONE
expect "one file per bill: 1,031 fresh + 157 BDRs kept (missing once; the first night removes no id)" \
  "$(count "$OUT/_data/ma" 'bill_*.json') $(distinct "$OUT/_data/ma")" "1188 1188"
expect "HB 5's votes: the newest scrape's" "$(count "$OUT/_data/ma" 'vote_event_*.json')" 1
expect "the state file: base 1,031, 157 streaks at 1" \
  "$(jq -c '[.base.bills, (.missing["2025"] | length), ([.missing["2025"][]] | unique)]' "$OUT/.windycivi/shrink_guard.json")" '[1031,157,[1]]'
expect "the tarball is this scrape's files only" "$(tar tzf "$CASE/night1/tarball.tgz" | grep -c 'bill_')" 1031
expect "committed: the subject as before, Scrape-Complete: yes" "$COMMIT_RC $(tip)" "0 🕷️ Scrape data for ma|yes"
expect "the state file is in the commit" "$(git -C "$CASE/origin.git" show main:.windycivi/shrink_guard.json | jq .base.bills)" 1031
expect "the state file records the session" "$(jq -r .session "$OUT/.windycivi/shrink_guard.json")" 2025
expect "the proof before removing anything" "$(echo "$LOG" | grep '^proof at ' | sed 's/^proof at [0-9a-f]*: //')" \
  "2059 paths to remove, 0 not in HEAD's tree, 0 missing objects (git cat-file --batch-check); 0 bill ids would be left without a file"
expect "the commit body: the cleanup line, then the trailer" \
  "$(git -C "$CASE/origin.git" log -1 --format=%b main | grep -v '^$' | tr '\n' '|')" \
  "Removed 2059 superseded auto-save copies, plus 0 files of ids missing from 3 complete scrapes in a row with every failed page named; all stay in git history.|Scrape-Complete: yes|"
expect "the step summary lists the missing bills kept, with streak and why" \
  "$(grep -c '^| BDR [0-9]* | 1 | streak < 3 |$' "$CASE/night1/scrape_summary")" 157
scrape "$(src nv 1031)"; scrape "$(src nv 1031)"
expect "after 3 complete scrapes without them, the 157 BDRs are gone" "$(count "$OUT/_data/ma" 'bill_*.json') $(jq -c '.missing' "$OUT/.windycivi/shrink_guard.json")" "1031 {}"
expect "night 3's commit body says so" "$(git -C "$CASE/origin.git" log -1 --format=%b main | head -1)" \
  "Removed 0 superseded auto-save copies, plus 157 files of ids missing from 3 complete scrapes in a row with every failed page named; all stay in git history."
expect "and the trailer still parses" "$(tip)" "🕷️ Scrape data for ma|yes"

echo "the same night against the folder (no state file, no tarball: the old comparison) is held"
repo nv-folder none "$PILE"; scrape "$(src nv 1031)"
expect "guard line" "$(guard)" \
  "🧮 Shrink guard: this scrape has 1031 bills; the base (the last complete scrape that lost nothing) has 1186. A scrape may lose up to 25 bills, 2% of a big session or 10% of a small one, and at least 1: 25 here, so the limit is 1161: held. The base stays 1186."
expect "the log says the count came from the folder" "$(echo "$LOG" | grep -c 'from _data/ma: no record of an earlier complete scrape')" 1
expect "a folder count isn't recorded as a base" "$(base_now)" null

echo "the folder fallback doesn't count this run's own auto-saves"
# 1,000 bills in the folder; tonight 30 are gone and 30 are new, and an auto-save has copied
# tonight's files in before the guard runs. Counting them, the base would be 1,030 and 1,000 held.
PILE="$TMP/pile/as"; bills "$PILE" "HB" 1 1000 1
AS="$TMP/src/as"; rm -rf "$AS"; bills "$AS" "HB" 31 1030 9
repo autosave-folder none "$PILE"; AUTOSAVE=1 FAKE_SLEEP=4 scrape "$AS"
expect "an auto-save ran" "$(git -C "$CASE/origin.git" log --format=%s main | grep -c '^🔄 Auto-save in-progress scrape' | sed 's/^[1-9][0-9]*$/yes/')" yes
expect "the base is the folder less tonight's files: 1,000, accepted" "$(guard | sed 's/.*has \([0-9]*\)\. A scrape.*the limit is [0-9]*: \([a-z]*\).*/\1 \2/')" "1000 accepted"
expect "the log says so" "$(echo "$LOG" | grep -c "less this run's own auto-saves")" 1

echo "the nightly tarball stands in on a repo's first night"
T12="$TMP/tgz12"; bills "$T12" "HB" 1 12 1; tar czf "$TMP/nightly12.tgz" -C "$T12" .
repo tgz none; SCRAPE_BASELINE_TGZ="$TMP/nightly12.tgz" scrape "$(src eleven 11)"
expect "compared with the tarball's 12 bills" "$(echo "$LOG" | grep -c "has 12 (from the nightly release's tarball)")" 1
expect "11 against 12: accepted, and the base stays 12 (recorded, from the nightly tarball)" "$(verdict) $(base_now) $(jq -r .base.at "$OUT/.windycivi/shrink_guard.json")" \
  "accepted. It is 1 below the base, so the base stays 12. 12 from the nightly tarball"

echo "the limit: max(1, floor(2% of base), min(25, floor(10% of base)))"
for c in "9 8 accepted" "9 7 held" "9 1 held" "36 33 accepted" "36 32 held" "250 225 accepted" "250 224 held" \
         "1000 975 accepted" "1000 974 held" "1300 1274 accepted" "1300 1273 held" "2000 1960 accepted" "2000 1959 held"; do
  set -- $c
  repo "limit-$1-$2" "$1"; scrape "$(src limit "$2")"
  expect "$2 against $1: $3" "$(verdict | cut -d. -f1)" "$3"
done

echo "no ratchet: small drops add up against the fixed base (1,000)"
repo steps 1000
for n in 990 980 975 974; do scrape "$(src steps "$n")"; echo "    $n: $(verdict)"; done
expect "990, 980, 975 accepted with the base at 1,000; 974 held" \
  "$(for i in 1 2 3 4; do grep '^🧮 Shrink guard:' "$CASE/night$i/log" | sed 's/.*the limit is [0-9]*: \([a-z]*\).*/\1/'; done | tr '\n' ' ')" "accepted accepted accepted held "
expect "the base never moved, nor its time and run" "$(jq -c '[.base.bills, .base.at, .base.run_id]' "$OUT/.windycivi/shrink_guard.json")" '[1000,"2027-01-01T00:00:00Z","1"]' 
scrape "$(src steps 1003)"
expect "a scrape with a gain moves it up" "$(verdict) $(base_now)" "accepted. It lost nothing, so the base is now 1003. 1003"

echo "held and merged: a drop over the limit (1,000 to 900)"
PILE="$TMP/pile/k"; bills "$PILE" "HB" 1 1000 1; bills "$PILE" "HB" 1 1000 2
for ((i = 1; i <= 1000; i += 100)); do vote "$PILE" "HB $i" 1 "$i" "Passage"; vote "$PILE" "HB $i" 2 "$i" "Passage"; done
org "$PILE" 1 1; org "$PILE" 2 1
K="$(src k 900)"; vote "$K" "HB 1" 9 1 "Third reading"; org "$K" 9 1
repo held 1000 "$PILE"; scrape "$K"
expect "guard line" "$(guard)" \
  "🧮 Shrink guard: this scrape has 900 bills; the base (the last complete scrape that lost nothing) has 1000. A scrape may lose up to 25 bills, 2% of a big session or 10% of a small one, and at least 1: 25 here, so the limit is 975: held. The base stays 1000."
expect "the held line says it's merged" "$(echo "$LOG" | grep -c '^⚠️ Held: 900 bills is below the limit of 975 (the base has 1000). Not taken as a complete scrape; merging')" 1
expect "failure type (unchanged)" "$(jq -r .failure_type "$OUT/scrape-summary.json")" P1_SHRINKING_OUTPUT
expect "SCRAPE_MERGED_DATA, not REPLACED" "$(env_of SCRAPE_MERGED_DATA)/$(env_of SCRAPE_REPLACED_DATA)" "true/"
expect "no tarball: the nightly release stays as it was" "$(ls "$CASE/night1/tarball.tgz" 2>/dev/null)" ""
expect "the base and the streaks don't move" "$(jq -c '[.base.bills, .missing]' "$OUT/.windycivi/shrink_guard.json")" '[1000,{}]'
expect "one file per bill: 900 fresh + 100 kept" "$(count "$OUT/_data/ma" 'bill_*.json') $(distinct "$OUT/_data/ma")" "1000 1000"
expect "the 100 the scrape lacks keep their newest old copy (scrape 2)" \
  "$(for f in "$OUT/_data/ma"/bill_*.json; do jq -r 'select((.identifier | ltrimstr("HB ") | tonumber) > 900) | .title' "$f"; done | sort | uniq -c | tr -s ' ')" " 100 scrape 2"
expect "votes follow their bill: HB 1's fresh one plus scrape 2's (held); the others' from scrape 2 only" \
  "$(count "$OUT/_data/ma" 'vote_event_*.json') $(votes_in "$OUT/_data/ma" | tr ';' '\n' | grep -c Passage)" "11 10"
expect "and those 9 are scrape 2's files" \
  "$(for ((i = 101; i <= 901; i += 100)); do ls "$OUT/_data/ma/$(name vote_event 2 $i)"; done 2>/dev/null | wc -l | tr -d ' ')" 9
expect "held: the older organizations stay too" "$(count "$OUT/_data/ma" 'organization_*.json')" 3
expect "committed: the merged subject, Scrape-Complete: no" "$COMMIT_RC $(tip)" "0 🧩 Merged scrape data for ma after shrink|no"
expect "the commit holds one file per bill" "$(git -C "$CASE/origin.git" ls-tree --name-only main _data/ma/ | grep -c '/bill_')" 1000
expect "held night 1: counted, not red yet" "$(jq .held_nights "$OUT/.windycivi/shrink_guard.json") $(env_of SHRINK_GUARD_HOLDING)" "1 "

echo "held 3 nights in a row: the run ends red, after the merge and the commit"
scrape "$K"
expect "night 2: not red yet" "$(jq .held_nights "$OUT/.windycivi/shrink_guard.json") $(env_of SHRINK_GUARD_HOLDING)" "2 "
scrape "$K"
expect "night 3: merged and committed as usual" "$COMMIT_RC $(tip) $(env_of SCRAPE_MERGED_DATA)" "0 🧩 Merged scrape data for ma after shrink|no true"
expect "night 3: the mark for the red step" "$(env_of SHRINK_GUARD_HOLDING)" \
  "ma: 3 nights held, fresh 900 vs base 1000; if the drop is real, reset the base (see README)"
expect "the red step: the error, exit 1" \
  "$(SHRINK_GUARD_HOLDING="$(env_of SHRINK_GUARD_HOLDING)" bash "$TMP/holding.sh"; echo "rc=$?")" \
  "::error title=Shrink guard holding::ma: 3 nights held, fresh 900 vs base 1000; if the drop is real, reset the base (see README)
rc=1"
expect "the red step comes after the commit step, and runs only with the mark" \
  "$(awk '/^    - name: Commit and push scraped files/ { c = NR } /^    - name: Fail the job if the shrink guard has held/ { h = NR; getline; print (h > c) " " $0 }' "$HERE/action.yml")" \
  "1       if: \${{ !cancelled() && env.SHRINK_GUARD_HOLDING != '' }}"
scrape "$(src k 1000)"
expect "an accepted night ends the count" "$(jq .held_nights "$OUT/.windycivi/shrink_guard.json") $(env_of SHRINK_GUARD_HOLDING)" "0 "

echo "the reset in the README works, with or without a state file"
RESET="$(sed -n 's/^    \(mkdir -p .windycivi && jq .*\)$/\1/p' "$HERE/README.md" | head -1)"
expect "the README has the reset line" "$([ -n "$RESET" ] && echo yes)" yes
( cd "$OUT" && eval "${RESET//<bills>/900}" )
expect "reset: base 900, held nights 0" "$(jq -c '[.base.bills, .held_nights, .base.run_id]' "$OUT/.windycivi/shrink_guard.json")" '[900,0,"reset by hand"]'
rm -f "$OUT/.windycivi/shrink_guard.json"; ( cd "$OUT" && eval "${RESET//<bills>/900}" )
expect "reset with no state file" "$(jq -c '[.base.bills, .held_nights]' "$OUT/.windycivi/shrink_guard.json")" '[900,0]'
scrape "$K"
expect "the next 900 is accepted" "$(verdict | cut -d. -f1)" accepted

echo "IL/FL-like drops (over 50%) are held, and lose no bill"
repo il 1900; scrape "$(src il 400)"
expect "IL-like 400 against 1,900: held" "$(verdict | cut -d. -f1)" held
PILE="$TMP/pile/fl"; bills "$PILE" "HB" 1 600 1
repo fl 600 "$PILE"; scrape "$(src fl 100)"
expect "FL-like 100 against 600: held" "$(verdict | cut -d. -f1)" held
expect "FL: 100 fresh, 500 kept, one copy each" "$(count "$OUT/_data/ma" 'bill_*.json') $(distinct "$OUT/_data/ma")" "600 600"

echo "failed pages (the log names them) keep their files and never count as gone (PA)"
PILE="$TMP/pile/pa"; bills "$PILE" "HB" 1 100 1
repo pa 100 "$PILE"
PA_LOG="12:00:00 ERROR openstates: Bill HB 99 did not scrape due to the page scraping error. Skip
12:00:01 WARNING openstates: Skipping HB 100 https://www.palegis.us/legislation/bills/2025/hb100, No title found
12:00:02 WARNING openstates: Skipping HB 98 https://www.palegis.us/legislation/bills/2025/hb98, No title found at https://www.palegis.us/x
12:00:03 WARNING fl.bills: SKIPPED BILL: HB 97 -- timeout after 3 retries"
for i in 1 2 3; do FAKE_LOG="$PA_LOG" scrape "$(src pa 96)"; done
expect "3 accepted nights: HB 97 to HB 100 still have their file; no streak" \
  "$(count "$OUT/_data/ma" 'bill_*.json') $(jq -c .missing "$OUT/.windycivi/shrink_guard.json")" "100 {}"
expect "the merge line says so (HB 98's line has two links; HB 97's is a SKIPPED BILL line)" \
  "$(grep -c '^merged (accepted): 96 fresh, 4 kept from an earlier copy (4 failed to load, 0 missing 1-2 times, 0 kept on a night with unnamed failures, 0 held), 0 gone' "$CASE/night3/log")" 1
expect "the log names them" "$(grep '^🧮 Failed pages this run' "$CASE/night3/log")" \
  "🧮 Failed pages this run: 4 bills named in the log (HB 100, HB 97, HB 98, HB 99); 0 failure lines that name no bill."

echo "a night with an unnamed failure moves no missing count"
PILE="$TMP/pile/un"; bills "$PILE" "HB" 1 100 1
repo unnamed 100 "$PILE"
FAKE_LOG="12:00:00 ERROR openstates: something broke" scrape "$(src un 98)"
FAKE_LOG="12:00:00 ERROR openstates: something broke" scrape "$(src un 98)"
FAKE_LOG="12:00:00 ERROR openstates: something broke" scrape "$(src un 98)"
expect "3 accepted nights, each with an unnamed failure: HB 99 and HB 100 kept, no streak" \
  "$(count "$OUT/_data/ma" 'bill_*.json') $(jq -c .missing "$OUT/.windycivi/shrink_guard.json")" "100 {}"
expect "the log says why" "$(grep -c '^   So tonight moves no missing count' "$CASE/night3/log")" 1
scrape "$(src un 98)"
expect "the first night with every failure named counts as 1" "$(jq -c '.missing["2025"]' "$OUT/.windycivi/shrink_guard.json")" '{"HB 100":1,"HB 99":1}'

echo "base 9: one id removed on its 3rd qualifying night brings the base to 8"
PILE="$TMP/pile/de"; bills "$PILE" "HB" 1 9 1
repo de 9 "$PILE"
for i in 1 2 3; do scrape "$(src de 8)"; done
expect "nights 1-3: 8 against 9 accepted (1 below)" "$(for i in 1 2 3; do grep '^🧮 Shrink guard' "$CASE/night$i/log" | sed 's/.*the limit is 8: //'; done | sort -u)" "accepted. It is 1 below the base, so the base stays 9."
expect "night 3: HB 9 gone, the base comes down by 1" "$(grep '^🧮 Base:' "$CASE/night3/log") $(base_now)" \
  "🧮 Base: 1 bills were removed tonight as gone, so the base comes down by 1: 9 to 8. 8"
scrape "$(src de 8)"
expect "the next 8-bill scrape is complete, not held" "$(verdict) $(tip)" "accepted. It lost nothing, so the base is now 8. 🕷️ Scrape data for ma|yes"
scrape "$(src de 7)"
expect "and the allowance (1) is whole again: 7 against 8 accepted" "$(verdict | cut -d. -f1)" accepted

echo "a missing list too long for one argument (over 128 KiB)"
LONG="HB-$(printf 'x%.0s' $(seq 1 120))"
PILE="$TMP/pile/long"; bills "$PILE" "$LONG" 1 1500 1
LS="$TMP/src/long"; rm -rf "$LS"; bills "$LS" "HB" 1 1500 9
repo long none "$PILE"; scrape "$LS"
expect "accepted, and 1,500 streaks written" "$RC $(jq '.missing["2025"] | length' "$OUT/.windycivi/shrink_guard.json")" "0 1500"

echo "a scrape with no bills when the base had some is held, however small"
NB="$TMP/src/nobills"; org "$NB" 9 1
repo nobills 10; scrape "$NB"
expect "0 against 10: held" "$(verdict | cut -d. -f1)" held

echo "a new repo: nothing to compare with, accepted"
repo new none; scrape "$(src ten 10)"
expect "guard line" "$(guard)" "🧮 Shrink guard: this scrape has 10 bills, and there is no earlier complete scrape to compare with: accepted. The base is now 10."
expect "state file" "$(base_now)" 10

echo "merge_scrape.sh fails on an accepted night: no wipe; the folder, the base and the streaks stay"
BROKEN="$TMP/broken"; cp -R "$HERE" "$BROKEN"
printf '#!/usr/bin/env bash\necho "merge_scrape: No space left on device" >&2\nexit 1\n' > "$BROKEN/merge_scrape.sh"
PILE="$TMP/pile/mf"; bills "$PILE" "HB" 1 100 1; bills "$PILE" "HB" 1 100 2; vote "$PILE" "HB 100" 2 1 "Passage"
repo mergefail 100 "$PILE"
printf '{"base": {"bills": 100, "at": "2027-01-01T00:00:00Z", "run_id": "1"}, "held_nights": 0, "missing": {"2025": {"HB 100": 2}}}\n' > "$OUT/.windycivi/shrink_guard.json"
git -C "$OUT" add -A && git -C "$OUT" commit -qm streaks && git -C "$OUT" push -q origin main 2>/dev/null
BEFORE="$(cd "$OUT" && git ls-files -s _data .windycivi/shrink_guard.json | git hash-object --stdin)"
SCRAPE_SH="$BROKEN/scrape.sh" scrape "$(src mf 99)"
expect "accepted by the guard" "$(verdict | cut -d. -f1)" accepted
expect "the warning names it" "$(echo "$LOG" | grep -c '^::warning::ma: this scrape passed the shrink guard, but merge_scrape.sh failed (its error is above), so it isn.t taken as complete: its files are copied into _data/ma, nothing is removed')" 1
expect "nothing removed: every earlier file is still committed" \
  "$(git -C "$CASE/origin.git" ls-tree -r --name-only main _data/ma | grep -c -F -f <(ls "$PILE" | sed 's|^|_data/ma/|'))" 201
expect "this scrape's 99 files are copied in" "$(git -C "$CASE/origin.git" ls-tree -r main _data | wc -l | tr -d ' ')" 300
expect "the state file is unchanged" "$(git -C "$CASE/origin.git" show main:.windycivi/shrink_guard.json | jq -c .)" \
  '{"base":{"bills":100,"at":"2027-01-01T00:00:00Z","run_id":"1"},"held_nights":0,"missing":{"2025":{"HB 100":2}}}'
expect "COPIED, not REPLACED, not MERGED; no tarball" "$(env_of SCRAPE_COPIED_DATA)/$(env_of SCRAPE_REPLACED_DATA)/$(env_of SCRAPE_MERGED_DATA)/$(ls "$CASE/night1/tarball.tgz" 2>/dev/null)" "true///"
expect "committed with Scrape-Complete: no" "$COMMIT_RC $(tip)" "0 🕷️ Scrape data for ma|no"

echo "the merge fails and so does the copy: the folder is left alone"
mkdir -p "$TMP/norsync"; printf '#!/usr/bin/env bash\nexit 23\n' > "$TMP/norsync/rsync"; chmod +x "$TMP/norsync/rsync"
repo copyfail 100 "$PILE"
EXTRA_PATH="$TMP/norsync" SCRAPE_SH="$BROKEN/scrape.sh" scrape "$(src mf 99)"
expect "the warning says so" "$(echo "$LOG" | grep -c "^::warning::ma: this scrape passed the shrink guard, but merge_scrape.sh failed and its files couldn.t be copied")" 1
expect "the committed folder is the one from before" "$(git -C "$CASE/origin.git" ls-tree -r main _data | wc -l | tr -d ' ') $(env_of SCRAPE_COPIED_DATA)" "201 "
expect "committed with Scrape-Complete: no" "$COMMIT_RC $(tip)" "0 🕷️ Scrape data for ma|no"

echo "the proof fails (a path to remove isn't committed): nothing is removed"
repo prooffail 100 "$PILE"
bill "$OUT/_data/ma" "HB 5" 0   # an older copy of HB 5, never committed
scrape "$(src mf 100)"
expect "the proof names it" "$(echo "$LOG" | grep -c "^merge_scrape: proof failed, so nothing is copied or removed: 1 paths not in HEAD.s tree, 0 objects missing")" 1
expect "copied in, nothing removed" "$(count "$OUT/_data/ma" 'bill_*.json') $(env_of SCRAPE_COPIED_DATA)/$(env_of SCRAPE_REPLACED_DATA)" "301 true/"
expect "committed with Scrape-Complete: no" "$(tip)" "🕷️ Scrape data for ma|no"

echo "a manual run of another session: the guard is skipped, nothing removed, nothing recorded"
PILE="$TMP/pile/os"; bills "$PILE" "HB" 1 30 1
repo othersession 30 "$PILE"
jq '.session = "2025"' "$OUT/.windycivi/shrink_guard.json" > "$OUT/g" && mv "$OUT/g" "$OUT/.windycivi/shrink_guard.json"
git -C "$OUT" add -A && git -C "$OUT" commit -qm session && git -C "$OUT" push -q origin main 2>/dev/null
OS="$TMP/src/os"; rm -rf "$OS"; bills "$OS" "SB" 1 60 9
SCRAPE_SESSION_TYPED=2023 SESSION_ARG=2023 scrape "$OS"
expect "the guard line says skipped" "$(guard | cut -c1-80)" "🧮 Shrink guard: skipped. This manual run scraped session 2023, not the repo's ow"
expect "copied in, nothing removed" "$(count "$OUT/_data/ma" 'bill_*.json') $(env_of SCRAPE_COPIED_DATA)/$(env_of SCRAPE_REPLACED_DATA)" "90 true/"
expect "the state file is as it was" "$(jq -c '[.base.bills, .session, .missing]' "$OUT/.windycivi/shrink_guard.json")" '[30,"2025",{}]'
expect "no tarball; committed with Scrape-Complete: no" "$(ls "$CASE/night1/tarball.tgz" 2>/dev/null)$(tip)" "🕷️ Scrape data for ma|no"
SCRAPE_SESSION_TYPED=2025 scrape "$(src os2 30)"
expect "a manual run that types the repo's own session is an ordinary night" "$(verdict | cut -d. -f1) $(tip)" "accepted 🕷️ Scrape data for ma|yes"
repo othersession-norecord none "$PILE"
SCRAPE_SESSION_TYPED=2023 SESSION_ARG=2023 scrape "$OS"
expect "no record yet: the folder's bills are all 2025, so 2023 is another session" "$(guard | grep -o '^🧮 Shrink guard: skipped\.')" "🧮 Shrink guard: skipped."

echo "a re-run: both sides changed .windycivi/shrink_guard.json; origin's side is kept and the push goes through"
RR="$TMP/rerun"; git init -q --bare -b main "$RR/origin.git"; git clone -q "$RR/origin.git" "$RR/a" 2>/dev/null
mkdir -p "$RR/a/_data/ma" "$RR/a/.windycivi"; echo '{}' > "$RR/a/_data/ma/bill_1.json"; echo '{"base": {"bills": 1}}' > "$RR/a/.windycivi/shrink_guard.json"
git -C "$RR/a" add -A && git -C "$RR/a" commit -qm seed && git -C "$RR/a" push -q origin HEAD:main 2>/dev/null
git clone -q "$RR/origin.git" "$RR/b" 2>/dev/null
echo '{"base": {"bills": 2}}' > "$RR/a/.windycivi/shrink_guard.json"; git -C "$RR/a" commit -qam "run A" && git -C "$RR/a" push -q origin HEAD:main 2>/dev/null
echo '{"base": {"bills": 3}}' > "$RR/b/.windycivi/shrink_guard.json"; echo '{"b": 1}' > "$RR/b/_data/ma/bill_2.json"
git -C "$RR/b" add -A && git -C "$RR/b" commit -qm "run B" -m "Scrape-Complete: yes"
(cd "$RR/b" && SCRAPE_COMPLETE=yes bash "$HERE/merge_keep_scrape.sh" ma main exact > "$RR/out" 2>&1); RRC=$?
expect "merged" "$RRC $(grep -c "shrink_guard.json changed on both sides: keeping origin" "$RR/out")" "0 1"
expect "origin's state file, run B's data" "$(jq -c .base "$RR/b/.windycivi/shrink_guard.json") $(ls "$RR/b/_data/ma" | tr '\n' ' ')" '{"bills":2} bill_1.json bill_2.json '
expect "and it pushes" "$(git -C "$RR/b" push -q origin HEAD:main 2>&1 && echo pushed)" pushed

echo "a held night with no nightly release goes on to the commit"
step "Ensure tarball exists" > "$TMP/ensure.sh"
expect "merged in, no tarball: goes on" "$(cd "$TMP" && env GITHUB_WORKSPACE="$TMP/none" SCRAPE_MERGED_DATA=true bash "$TMP/ensure.sh" >/dev/null 2>&1; echo $?)" 0
expect "nothing new and no tarball: stops, as before" "$(cd "$TMP" && env GITHUB_WORKSPACE="$TMP/none" bash "$TMP/ensure.sh" >/dev/null 2>&1; echo $?)" 1
expect "the download may fail then" "$(grep -c "continue-on-error: \${{ env.SCRAPE_MERGED_DATA == 'true' || env.SCRAPE_COPIED_DATA == 'true' }}" "$HERE/action.yml")" 1

echo "a failed scrape: the commit (warning history) keeps its subject and says no"
repo failed 12 "$T12"; FAKE_RUN_EXIT=1 scrape "$(src ten 10)"
expect "commit" "$(tip)" "🕷️ Scrape data for ma|no"

echo "the 30-minute auto-save says no"
repo autosave 12 "$T12"; AUTOSAVE=1 FAKE_SLEEP=4 scrape "$(src ten 12)"
expect "auto-save commits, subject as before, Scrape-Complete: no" \
  "$(git -C "$CASE/origin.git" log --format='%s|%(trailers:key=Scrape-Complete,valueonly)' main | grep '^🔄 Auto-save in-progress scrape for ma - ' | sed 's/ - 20[^|]*|/|/' | sort -u)" \
  "🔄 Auto-save in-progress scrape for ma|no"
expect "the final commit after them: yes" "$(tip)" "🕷️ Scrape data for ma|yes"

echo "merge_keep_scrape.sh's merge commit carries the caller's trailer"
MK="$TMP/mk"; git init -q --bare -b main "$MK/origin.git"; git clone -q "$MK/origin.git" "$MK/a" 2>/dev/null
mkdir -p "$MK/a/_data/ma"; echo '{}' > "$MK/a/_data/ma/bill_1.json"
git -C "$MK/a" add -A && git -C "$MK/a" commit -qm seed && git -C "$MK/a" push -q origin HEAD:main 2>/dev/null
git clone -q "$MK/origin.git" "$MK/b" 2>/dev/null
echo x > "$MK/b/README.md"; git -C "$MK/b" add -A && git -C "$MK/b" commit -qm other && git -C "$MK/b" push -q origin HEAD:main 2>/dev/null
echo '{"a": 1}' > "$MK/a/_data/ma/bill_2.json"; git -C "$MK/a" add -A && git -C "$MK/a" commit -qm run -m "Scrape-Complete: yes"
(cd "$MK/a" && SCRAPE_COMPLETE=yes bash "$HERE/merge_keep_scrape.sh" ma main exact >/dev/null 2>&1)
expect "merge commit: subject as before, Scrape-Complete: yes" \
  "$(git -C "$MK/a" log -1 --format='%s|%(trailers:key=Scrape-Complete,valueonly)')" "🔄 Auto-merge: kept scraped data|yes"
# Format's read: the newest commit that touched _data/<state>, so a workflow commit on top doesn't
# hide it, and an exact merge resolves to the scrape commit's trailer.
mkdir -p "$MK/a/.github"; echo x > "$MK/a/.github/w.yml"; git -C "$MK/a" add -A && git -C "$MK/a" commit -qm "chore: update workflow files"
expect "the tip alone reads empty" "$(git -C "$MK/a" log -1 --format='%(trailers:key=Scrape-Complete,valueonly)' | tr -d '\n')" ""
expect "read through _data/ma: the scrape commit's yes" "$(git -C "$MK/a" log -1 --format='%s|%(trailers:key=Scrape-Complete,valueonly)' -- _data/ma | tr -d '\n')" "run|yes"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
