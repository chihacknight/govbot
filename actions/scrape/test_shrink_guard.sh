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
expect "votes follow their bill: HB 1 the fresh one; HB 2 scrape 2's pair (its newest with votes), not scrape 1's; HB 3 its own" \
  "$(votes_in "$D")" "HB 1 Third reading;HB 2 Passage;HB 2 Passage;HB 3 Passage;"
expect "HB 2's votes are scrape 2's files" "$(ls "$D" | grep -c -F -e "$(name vote_event 2 2)" -e "$(name vote_event 2 3)")" 2
expect "only the fresh organization" "$(ls "$D" | grep '^organization_' | tr '\n' ' ')" "$(name organization 9 1) "
expect "the jurisdiction file is the fresh one" "$(jq -r .name "$D"/jurisdiction_*.json)" fresh
expect "it says what it did" "$(echo "$OUT" | tail -1)" \
  "merged (held): 2 fresh, 2 kept from an earlier copy (0 failed to load, 0 missing 1-2 times, 2 held), 0 gone, 11 files removed"
expect "a held scrape moves no streak" "$(cat "$TMP/m1/streaks")" ""
OUT2="$(bash "$M" held "$F" "$D" "" "" "$TMP/m1/streaks" 2>&1)"
expect "the same scrape again changes nothing" "$(echo "$OUT2" | tail -1 | sed 's/.*gone, //') $(bills_in "$D")" \
  "0 files removed ? ?;HB 1 9;HB 2 3;HB 3 1;HB 4 9;"
expect "bad arguments: exit 1" "$(bash "$M" held "$TMP/none" "$D" "" "" "$TMP/x" >/dev/null 2>&1; echo $?)" 1

echo "merge_scrape.sh, accepted: the same folder, the first night (no streaks yet)"
D="$TMP/m2/data"; F="$TMP/m2/fresh"; pile "$D"; fresh1 "$F"
OUT="$(bash "$M" accepted "$F" "$D" "" "" "$TMP/m2/streaks" 2>&1)"
expect "one file per bill; HB 2 and HB 3, missing once, keep their newest copy" "$(bills_in "$D")" "? ?;HB 1 9;HB 2 3;HB 3 1;HB 4 9;"
expect "their streaks start at 1" "$(tr '\t' ' ' < "$TMP/m2/streaks" | tr '\n' ';')" "2025 HB 2 1;2025 HB 3 1;"
expect "votes as on a held night" "$(votes_in "$D")" "HB 1 Third reading;HB 2 Passage;HB 2 Passage;HB 3 Passage;"
expect "line" "$(echo "$OUT" | tail -1)" \
  "merged (accepted): 2 fresh, 2 kept from an earlier copy (0 failed to load, 2 missing 1-2 times, 0 held), 0 gone, 11 files removed"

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
  FAKE_SRC="$1" PATH="$TMP/bin:$PATH" SCRAPE_AUTOSAVE_INTERVAL="${AUTOSAVE:-100000}" GITHUB_ENV="$ENVF" \
    bash "$HERE/scrape.sh" ma openstates/scrapers:latest "$n/work" "$OUT" '{}' main 2025 "" > "$n/log" 2>&1
  RC=$?; LOG="$(cat "$n/log")"
  grep -E '^[A-Z_]+=' "$ENVF" > "$n/env.sh"
  ( cd "$OUT" && set -a && . "$n/env.sh"; set +a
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
  "🧮 Shrink guard: this scrape has 1031 bills; the base (the last complete scrape that lost nothing) has 1029. A scrape may be up to 25 bills or 2% (whichever is more) below it: 25 here, so the limit is 1004: accepted. It lost nothing, so the base is now 1031."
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
scrape "$(src nv 1031)"; scrape "$(src nv 1031)"
expect "after 3 complete scrapes without them, the 157 BDRs are gone" "$(count "$OUT/_data/ma" 'bill_*.json') $(jq -c '.missing' "$OUT/.windycivi/shrink_guard.json")" "1031 {}"

echo "the same night against the folder (no state file, no tarball: the old comparison) is held"
repo nv-folder none "$PILE"; scrape "$(src nv 1031)"
expect "guard line" "$(guard)" \
  "🧮 Shrink guard: this scrape has 1031 bills; the base (the last complete scrape that lost nothing) has 1186. A scrape may be up to 25 bills or 2% (whichever is more) below it: 25 here, so the limit is 1161: held. The base stays 1186."
expect "the log says the count came from the folder" "$(echo "$LOG" | grep -c 'from _data/ma: no record of an earlier complete scrape')" 1
expect "a folder count isn't recorded as a base" "$(base_now)" null

echo "the nightly tarball stands in on a repo's first night"
T12="$TMP/tgz12"; bills "$T12" "HB" 1 12 1; tar czf "$TMP/nightly12.tgz" -C "$T12" .
repo tgz none; SCRAPE_BASELINE_TGZ="$TMP/nightly12.tgz" scrape "$(src ten 10)"
expect "compared with the tarball's 12 bills" "$(echo "$LOG" | grep -c "has 12 (from the nightly release's tarball)")" 1
expect "10 against 12: accepted, and the base stays 12 (recorded)" "$(verdict) $(base_now)" "accepted. It is 2 below the base, so the base stays 12. 12"

echo "the limit: up to 25 bills or 2% below the base, whichever is more"
for c in "1000 975 accepted" "1000 974 held" "2000 1960 accepted" "2000 1959 held"; do
  set -- $c
  repo "limit-$1-$2" "$1"; scrape "$(src limit "$2")"
  expect "$2 against $1: $3" "$(verdict | cut -d. -f1)" "$3"
done

echo "no ratchet: small drops add up against the fixed base (1,000)"
repo steps 1000
for n in 990 980 975 974; do scrape "$(src steps "$n")"; echo "    $n: $(verdict)"; done
expect "990, 980, 975 accepted with the base at 1,000; 974 held" \
  "$(for i in 1 2 3 4; do grep '^🧮' "$CASE/night$i/log" | sed 's/.*the limit is [0-9]*: \([a-z]*\).*/\1/'; done | tr '\n' ' ')" "accepted accepted accepted held "
expect "the base never moved" "$(base_now)" 1000
scrape "$(src steps 1003)"
expect "a scrape with a gain moves it up" "$(verdict) $(base_now)" "accepted. It lost nothing, so the base is now 1003. 1003"

echo "held and merged: a drop over the limit (1,000 to 900)"
PILE="$TMP/pile/k"; bills "$PILE" "HB" 1 1000 1; bills "$PILE" "HB" 1 1000 2
for ((i = 1; i <= 1000; i += 100)); do vote "$PILE" "HB $i" 1 "$i" "Passage"; vote "$PILE" "HB $i" 2 "$i" "Passage"; done
org "$PILE" 1 1; org "$PILE" 2 1
K="$(src k 900)"; vote "$K" "HB 1" 9 1 "Third reading"; org "$K" 9 1
repo held 1000 "$PILE"; scrape "$K"
expect "guard line" "$(guard)" \
  "🧮 Shrink guard: this scrape has 900 bills; the base (the last complete scrape that lost nothing) has 1000. A scrape may be up to 25 bills or 2% (whichever is more) below it: 25 here, so the limit is 975: held. The base stays 1000."
expect "the held line says it's merged" "$(echo "$LOG" | grep -c '^⚠️ Held: 900 bills is below the limit of 975 (the base has 1000). Not taken as a complete scrape; merging')" 1
expect "failure type (unchanged)" "$(jq -r .failure_type "$OUT/scrape-summary.json")" P1_SHRINKING_OUTPUT
expect "SCRAPE_MERGED_DATA, not REPLACED" "$(env_of SCRAPE_MERGED_DATA)/$(env_of SCRAPE_REPLACED_DATA)" "true/"
expect "no tarball: the nightly release stays as it was" "$(ls "$CASE/night1/tarball.tgz" 2>/dev/null)" ""
expect "the base and the streaks don't move" "$(jq -c '[.base.bills, .missing]' "$OUT/.windycivi/shrink_guard.json")" '[1000,{}]'
expect "one file per bill: 900 fresh + 100 kept" "$(count "$OUT/_data/ma" 'bill_*.json') $(distinct "$OUT/_data/ma")" "1000 1000"
expect "the 100 the scrape lacks keep their newest old copy (scrape 2)" \
  "$(for f in "$OUT/_data/ma"/bill_*.json; do jq -r 'select((.identifier | ltrimstr("HB ") | tonumber) > 900) | .title' "$f"; done | sort | uniq -c | tr -s ' ')" " 100 scrape 2"
expect "votes follow their bill: HB 1's fresh one; the others' from scrape 2 only" \
  "$(count "$OUT/_data/ma" 'vote_event_*.json') $(votes_in "$OUT/_data/ma" | tr ';' '\n' | grep -c Passage)" "10 9"
expect "and those 9 are scrape 2's files" \
  "$(for ((i = 101; i <= 901; i += 100)); do ls "$OUT/_data/ma/$(name vote_event 2 $i)"; done 2>/dev/null | wc -l | tr -d ' ')" 9
expect "only the fresh organization" "$(count "$OUT/_data/ma" 'organization_*.json')" 1
expect "committed: the merged subject, Scrape-Complete: no" "$COMMIT_RC $(tip)" "0 🧩 Merged scrape data for ma after shrink|no"
expect "the commit holds one file per bill" "$(git -C "$CASE/origin.git" ls-tree --name-only main _data/ma/ | grep -c '/bill_')" 1000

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
12:00:01 WARNING openstates: Skipping HB 100 https://www.palegis.us/legislation/bills/2025/hb100, No title found"
for i in 1 2 3; do FAKE_LOG="$PA_LOG" scrape "$(src pa 98)"; done
expect "3 accepted nights: HB 99 and HB 100 still have their file; no streak" \
  "$(count "$OUT/_data/ma" 'bill_*.json') $(jq -c .missing "$OUT/.windycivi/shrink_guard.json")" "100 {}"
expect "the merge line says so" "$(grep -c '^merged (accepted): 98 fresh, 2 kept from an earlier copy (2 failed to load, 0 missing 1-2 times, 0 held), 0 gone' "$CASE/night3/log")" 1

echo "a scrape with no bills when the base had some is held, however small"
NB="$TMP/src/nobills"; org "$NB" 9 1
repo nobills 10; scrape "$NB"
expect "0 against 10: held" "$(verdict | cut -d. -f1)" held

echo "a new repo: nothing to compare with, accepted"
repo new none; scrape "$(src ten 10)"
expect "guard line" "$(guard)" "🧮 Shrink guard: this scrape has 10 bills, and there is no earlier complete scrape to compare with: accepted. The base is now 10."
expect "state file" "$(base_now)" 10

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
echo '{"a": 1}' > "$MK/a/_data/ma/bill_2.json"; git -C "$MK/a" add -A && git -C "$MK/a" commit -qm run
(cd "$MK/a" && SCRAPE_COMPLETE=yes bash "$HERE/merge_keep_scrape.sh" ma main exact >/dev/null 2>&1)
expect "merge commit: subject as before, Scrape-Complete: yes" \
  "$(git -C "$MK/a" log -1 --format='%s|%(trailers:key=Scrape-Complete,valueonly)')" "🔄 Auto-merge: kept scraped data|yes"

if [ "$fails" -eq 0 ]; then echo "OK"; else echo "FAILED: $fails"; exit 1; fi
