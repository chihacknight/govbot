#!/usr/bin/env bash
# Bring a finished scrape into _data/<state>, one file per bill. Used by scrape.sh on every scrape
# that exits 0 with files: an accepted one and one the shrink guard holds.
#
# Usage: merge_scrape.sh <accepted|held> <fresh_dir> <data_dir> <streaks_in> <failed_ids> <streaks_out>
#   fresh_dir:   this run's whole scrape (scrape.sh's _working/_data/<state>); only read.
#   data_dir:    the checkout's _data/<state>: what earlier scrapes and this run's auto-saves left.
#   streaks_in:  TSV "<session>\t<identifier>\t<n>": how many qualifying complete scrapes in a row
#                have lacked the bill (from .windycivi/shrink_guard.json). May be empty or missing.
#   failed_ids:  one identifier per line: bills whose page failed to load this run, as the scrape
#                log names them (failed_pages.awk). May be empty or missing.
#   streaks_out: written: the streaks after this scrape, same form as streaks_in.
#
# The rules, for each bill (matched by legislative_session + identifier, read from the file):
# - In the fresh scrape: the fresh file. Every older copy of it is removed, and its streak ends.
# - Not in the fresh scrape: it keeps only its newest older copy, newest by the time in its
#   version-1 UUID file name (bill_<uuid1>.json), which keeps its name. Then:
#   - held scrape: nothing more; a held scrape isn't complete, so streaks don't move.
#   - accepted scrape, its page failed this run (in failed_ids): it keeps its copy, and its streak
#     starts again from 0. A page that failed to load isn't a bill gone from the site.
#   - accepted scrape on a night with a failure the log doesn't tie to a bill
#     (MERGE_SCRAPE_UNNAMED > 0): it keeps its copy, and its streak doesn't move. That night
#     counts toward no one's removal (Ruth, 2027-01-02): the unnamed failure may be this bill.
#   - accepted scrape, otherwise: its streak goes up by one. At 3 (missing from 3 complete scrapes
#     in a row with every failed page named) it is gone: every copy of it, and its votes, is removed.
#     Below 3 it keeps its copy.
# - Votes (vote_event_*.json, matched to their bill by legislative_session + bill_identifier)
#   follow their bill: the fresh votes of a bill where the fresh scrape has any, and on a held
#   night also the newest older scrape's votes for it (a cut-short votes scrape may have stopped
#   halfway through them); else the votes of the newest older scrape that had votes for it, and no
#   older ones; none when the bill is gone. A scrape is told by the UUID's last two fields (clock
#   sequence and node), the same for every file one scraper process writes when Python's uuid1
#   uses the system's libuuid (checked on the NV, IA and PA folders). Without libuuid the clock
#   sequence is random per file, so when the fresh scrape has more than 5 of these pairs the
#   scrapes can't be told apart, and no older vote of a bill without fresh votes is removed.
#   Votes aren't matched by date and motion: PA has real pairs of votes with the same date and
#   motion. A vote whose bill is in neither folder goes on an accepted scrape (as the old wipe did)
#   and stays on a held one; it stays on an accepted one too when some bill file can't be read or
#   has no identifier, since it may be that bill's.
# - Other files (jurisdiction, organization, event, ...): on an accepted scrape the fresh ones of a
#   kind replace the older ones of that kind; a kind the fresh scrape has none of is left alone. On
#   a held scrape the older ones stay too: a cut-short scrape may lack some (an event scraper's
#   events), and they aren't matched one by one.
# - Left alone, never removed: a file it can't read as JSON, a bill with no identifier, and a bill
#   or vote file whose name isn't a version-1 UUID (it can't be dated, so it is never "older").
# - A held scrape never removes the only copy of a bill.
# The fresh files are copied in first and older copies removed after, so a failure partway leaves
# extra copies, never a missing bill. A name that is in the fresh scrape is never removed.
#
# MERGE_SCRAPE_GIT=1: before copying or removing anything, prove (in data_dir's git checkout) that
# every path it would remove is in the tree of HEAD with its object present (git ls-tree, then
# git cat-file --batch-check: 0 missing), and that no bill id would be left without a file except
# the gone ones. If either fails it copies and removes nothing, and exits 1.
# MERGE_SCRAPE_DRY_RUN=1: decide, prove and report; copy and remove nothing.
# MERGE_SCRAPE_LISTS=<dir>: also write remove.txt, kept.tsv ("<why>\t<session>\t<identifier>\t
# <streak>" per bill kept from an earlier copy, "gone" lines too) and counts.env there.
# Prints what it did; the last line is "merged (<mode>): <n> fresh, <n> kept from an earlier copy
# (<n> failed to load, <n> missing 1-2 times, <n> kept on a night with unnamed failures, <n> held),
# <n> gone, <n> files removed".
# Exit 0: done. Exit 1: nothing changed (bad arguments, the index or the proof failed).
set -uo pipefail
MODE="${1:-}"; FRESH="${2:-}"; DATA="${3:-}"; STREAKS_IN="${4:-}"; FAILED="${5:-}"; STREAKS_OUT="${6:-}"
case "$MODE" in accepted|held) ;; *) echo "merge_scrape: mode must be accepted or held, not '$MODE'" >&2; exit 1 ;; esac
[ -d "$FRESH" ] && [ -d "$DATA" ] || { echo "merge_scrape: no such folder: '$FRESH' or '$DATA'" >&2; exit 1; }
[ -n "$STREAKS_OUT" ] || { echo "merge_scrape: no streaks_out given" >&2; exit 1; }
GONE_AT=3
MAX_SCRAPES=5   # distinct (clock sequence, node) pairs in one fresh scrape before they're not trusted
UNNAMED="${MERGE_SCRAPE_UNNAMED:-0}"
case "$UNNAMED" in ''|*[!0-9]*) UNNAMED=1 ;; esac   # not a count: the safe side

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
: > "$WORK/streaks_in.tsv"; [ -z "$STREAKS_IN" ] || [ ! -f "$STREAKS_IN" ] || cp "$STREAKS_IN" "$WORK/streaks_in.tsv"
: > "$WORK/failed.txt"; [ -z "$FAILED" ] || [ ! -f "$FAILED" ] || cp "$FAILED" "$WORK/failed.txt"

# name, session, identifier (bills), bill identifier (votes); "!" in the session field when the
# file isn't readable JSON. One jq per 200 files; a batch that fails (one bad file stops jq) is
# read again one file at a time, so a lone bad file costs only itself.
JQ_PROG='[ (input_filename | split("/") | last),
           ((.legislative_session? // "") | tostring),
           ((.identifier? // "") | tostring),
           ((.bill_identifier? // ((.bill? // "") | tostring
              | if startswith("~") then (.[1:] | fromjson? | .identifier? // "") else "" end)) | tostring)
         ] | @tsv'
export JQ_PROG
index_dir() {  # <dir> -> TSV on stdout
  find "$1" -maxdepth 1 -type f -name '*.json' -print0 2>/dev/null |
    xargs -0 -n 200 sh -c '
      if out="$(jq -r "$JQ_PROG" "$@" 2>/dev/null)"; then
        [ -z "$out" ] || printf "%s\n" "$out"
      else
        for f in "$@"; do
          jq -r "$JQ_PROG" "$f" 2>/dev/null || printf "%s\t!\t\t\n" "$(basename "$f")"
        done
      fi' _
}
index_dir "$FRESH" > "$WORK/fresh.tsv" || { echo "merge_scrape: couldn't index $FRESH" >&2; exit 1; }
index_dir "$DATA" > "$WORK/data.tsv" || { echo "merge_scrape: couldn't index $DATA" >&2; exit 1; }

# Decide. Files, in this order: the streaks, the failed ids, the fresh index, the folder index.
# Writes remove.txt, kept.tsv and streaks_out.tsv; prints the counts. (No apostrophes in this
# program: it is in single quotes.)
AWK_UUID='
  # A sortable time and the scrape (clock sequence + node) from a version-1 UUID name; "" otherwise.
  # (No {n} intervals: not every awk has them.)
  function uuid(n,   u, p) {
    u = n; sub(/\.json$/, "", u); sub(/.*_/, "", u)
    if (split(u, p, "-") != 5 || length(p[1]) != 8 || length(p[2]) != 4 || length(p[3]) != 4 ||
        length(p[4]) != 4 || length(p[5]) != 12 || substr(p[3], 1, 1) != "1" || u ~ /[^0-9a-f-]/) {
      T = ""; S = ""; return
    }
    T = substr(p[3], 2) p[2] p[1]; S = p[4] "-" p[5]
  }
  function kind(n) { return n ~ /^bill_/ ? "bill" : (n ~ /^vote_event_/ ? "vote" : "other") }
  function prefix(n) { sub(/_.*/, "", n); return n }'
awk -F'\t' -v mode="$MODE" -v gone_at="$GONE_AT" -v max_scrapes="$MAX_SCRAPES" -v unnamed="$UNNAMED" \
    -v remove="$WORK/remove.txt" -v kept="$WORK/kept.tsv" -v streaks_out="$WORK/streaks_out.tsv" "$AWK_UUID"'
  function rm(n, isgone) { print n > remove; removed++; if (isgone) rmgone++ }
  FILENAME == ARGV[1] { if ($2 != "") streak[$1 SUBSEP $2] = $3 + 0; next }
  FILENAME == ARGV[2] { if ($0 != "") failed[$0] = 1; next }
  FILENAME == ARGV[3] {  # the fresh scrape
    infresh[$1] = 1; k = kind($1)
    uuid($1); if (S != "" && !(S in fscrape)) { fscrape[S] = 1; nfscrapes++ }
    if (k == "bill" && ($2 == "!" || $3 == "")) unreadbill = 1
    if ($2 == "!") next
    if (k == "bill" && $3 != "") fbill[$2 SUBSEP $3] = 1
    else if (k == "vote") fvote[$2 SUBSEP $4] = 1
    else if (k == "other") fother[prefix($1)] = 1
    next
  }
  {  # the folder
    n = $1; k = kind(n)
    if (n in infresh) next
    if (k == "bill" && ($2 == "!" || $3 == "")) { unreadbill = 1; next }
    if ($2 == "!") next
    if (k == "bill") {
      uuid(n); if (T == "") next   # not a version-1 name: left alone
      g = $2 SUBSEP $3; dbill[g] = 1
      if (g in fbill) { rm(n); next }
      bn++; bname[bn] = n; bgroup[bn] = g
      if (!(g in best) || T > bestt[g] || (T == bestt[g] && n > best[g])) { best[g] = n; bestt[g] = T; bid[g] = $3; bses[g] = $2 }
    } else if (k == "vote") {
      uuid(n); if (T == "") next   # not a version-1 name: left alone
      g = $2 SUBSEP $4
      if ((g in fvote) && mode == "accepted") { rm(n); next }
      vn++; vname[vn] = n; vgroup[vn] = g; vscrape[vn] = S
      if (!(g in vbest) || T > vbestt[g] || (T == vbestt[g] && n > vbest[g])) { vbest[g] = n; vbestt[g] = T; vbests[g] = S }
    } else if (mode == "accepted" && prefix(n) in fother) rm(n)
  }
  END {
    # Bills the fresh scrape lacks: keep the newest copy, or (accepted, 3 qualifying nights in a
    # row) drop them all.
    for (g in best) {
      s = (g in streak) ? streak[g] : 0
      if (mode == "held") { why = "held"; nheld++ }
      else if (bid[g] in failed) { why = "failed"; s = 0; nfailed++ }
      else if (unnamed > 0) { why = "unnamed"; nunnamed++ }
      else {
        s++
        if (s >= gone_at) { gone[g] = 1; ngone++; printf "gone\t%s\t%s\t%d\n", bses[g], bid[g], s > kept; continue }
        why = "missing"; nmissing++
      }
      if (s > 0) printf "%s\t%s\t%d\n", bses[g], bid[g], s > streaks_out
      printf "%s\t%s\t%s\t%d\n", why, bses[g], bid[g], s > kept
    }
    for (i = 1; i <= bn; i++) { g = bgroup[i]; if (g in gone) rm(bname[i], 1); else if (bname[i] != best[g]) rm(bname[i]) }
    # Votes: follow their bill.
    trust = (nfscrapes <= max_scrapes)
    for (i = 1; i <= vn; i++) {
      g = vgroup[i]
      if (g in gone) { rm(vname[i], 1); continue }
      # A vote whose bill is in neither folder goes, on an accepted scrape, unless some bill file
      # could not be read (or had no identifier): it may be that bill, whose file stays, so its
      # votes stay too.
      if (mode == "accepted" && !unreadbill && !(g in fbill) && !(g in dbill)) { rm(vname[i]); continue }
      if (trust && vscrape[i] != vbests[g]) rm(vname[i])
    }
    for (g in fbill) nfresh++
    printf "%d %d %d %d %d %d %d %d %d %d\n", nfresh + 0, nfailed + 0, nmissing + 0, nheld + 0, ngone + 0, \
      removed + 0, nfailed + nmissing + nheld + nunnamed, nunnamed + 0, rmgone + 0, trust
  }' "$WORK/streaks_in.tsv" "$WORK/failed.txt" "$WORK/fresh.tsv" "$WORK/data.tsv" > "$WORK/counts.txt" ||
  { echo "merge_scrape: couldn't decide" >&2; exit 1; }
touch "$WORK/remove.txt" "$WORK/kept.tsv" "$WORK/streaks_out.tsv"
read -r N_FRESH N_FAILED N_MISSING N_HELD N_GONE N_REMOVED N_KEPT N_UNNAMED N_GONE_FILES TRUST < "$WORK/counts.txt"
N_SUPERSEDED=$(( N_REMOVED - N_GONE_FILES ))
LC_ALL=C sort -u "$WORK/remove.txt" | { grep -v '^$' || true; } > "$WORK/remove.sorted"
[ "$TRUST" = 1 ] || echo "merge_scrape: the fresh scrape has more than ${MAX_SCRAPES} (clock sequence, node) pairs, so scrapes can't be told apart: no older vote of a bill without fresh votes is removed."

# The proof, before anything is copied or removed.
if [ "${MERGE_SCRAPE_GIT:-}" = 1 ]; then
  proof_fail() { echo "merge_scrape: proof failed, so nothing is copied or removed: $1" >&2; exit 1; }
  HEAD_SHA="$(git -C "$DATA" rev-parse --verify -q HEAD)" || proof_fail "_data isn't in a git checkout with a commit"
  TAB="$(printf '\t')"
  # Every removed path in HEAD's tree, and its object there.
  ( cd "$DATA" && git ls-tree HEAD . ) > "$WORK/ls-tree.txt" 2>/dev/null || proof_fail "git ls-tree failed"
  awk -F'\t' '{ split($1, a, " "); print $2 "\t" a[3] }' "$WORK/ls-tree.txt" | LC_ALL=C sort -t "$TAB" -k1,1 > "$WORK/tree.tsv"
  LC_ALL=C join -t "$TAB" "$WORK/remove.sorted" "$WORK/tree.tsv" > "$WORK/removed_in_tree.tsv"
  NOT_IN_TREE=$(( $(wc -l < "$WORK/remove.sorted") - $(wc -l < "$WORK/removed_in_tree.tsv") ))
  MISSING_OBJ=$(cut -f2 "$WORK/removed_in_tree.tsv" | git -C "$DATA" cat-file --batch-check | grep -c ' missing$' || true)
  # Every bill id keeps a file, except the gone ones: what is left is the folder less the removed
  # names, plus the fresh scrape.
  NO_FILE=$(awk -F'\t' '
    FILENAME == ARGV[1] { rmd[$0] = 1; next }
    FILENAME == ARGV[2] { if ($1 == "gone") gone[$2 SUBSEP $3] = 1; next }
    $1 ~ /^bill_/ && $2 != "!" && $3 != "" { g = $2 SUBSEP $3; want[g] = 1; if (!($1 in rmd)) have[g] = 1 }
    END { for (g in want) if (!(g in have) && !(g in gone)) n++; print n + 0 }' \
    "$WORK/remove.sorted" "$WORK/kept.tsv" "$WORK/fresh.tsv" "$WORK/data.tsv")
  echo "proof at ${HEAD_SHA:0:12}: $(wc -l < "$WORK/remove.sorted" | tr -d ' ') paths to remove, ${NOT_IN_TREE} not in HEAD's tree, ${MISSING_OBJ} missing objects (git cat-file --batch-check); ${NO_FILE} bill ids would be left without a file"
  [ "$NOT_IN_TREE" -eq 0 ] && [ "$MISSING_OBJ" -eq 0 ] || proof_fail "${NOT_IN_TREE} paths not in HEAD's tree, ${MISSING_OBJ} objects missing"
  [ "$NO_FILE" -eq 0 ] || proof_fail "${NO_FILE} bill ids would be left without a file"
fi

if [ -n "${MERGE_SCRAPE_LISTS:-}" ]; then
  mkdir -p "$MERGE_SCRAPE_LISTS"
  cp "$WORK/remove.sorted" "$MERGE_SCRAPE_LISTS/remove.txt"
  sort "$WORK/kept.tsv" > "$MERGE_SCRAPE_LISTS/kept.tsv"
  printf 'N_SUPERSEDED=%s\nN_GONE_FILES=%s\nN_GONE=%s\nN_REMOVED=%s\nN_UNNAMED=%s\n' \
    "$N_SUPERSEDED" "$N_GONE_FILES" "$N_GONE" "$N_REMOVED" "$N_UNNAMED" > "$MERGE_SCRAPE_LISTS/counts.env"
fi
if [ "${MERGE_SCRAPE_DRY_RUN:-}" != 1 ]; then
  # Copy first (as the old accepted path did), then remove.
  if command -v rsync >/dev/null 2>&1; then
    rsync -a "$FRESH/" "$DATA/" || { echo "merge_scrape: copy failed; nothing removed" >&2; exit 1; }
  else
    cp -R "$FRESH"/. "$DATA"/ || { echo "merge_scrape: copy failed; nothing removed" >&2; exit 1; }
  fi
  # In batches (PA's first night removes about 277,000 files). Names are plain file names in DATA.
  if [ -s "$WORK/remove.sorted" ]; then
    tr '\n' '\0' < "$WORK/remove.sorted" | (cd "$DATA" && xargs -0 -n 500 rm -f --) ||
      echo "merge_scrape: some older copies couldn't be removed; they stay as extra copies" >&2
  fi
fi
sort "$WORK/streaks_out.tsv" > "$STREAKS_OUT"

list() {  # <why pattern> -> up to 30 identifiers
  awk -F'\t' -v w="$1" '$1 ~ w { print $3 }' "$WORK/kept.tsv" | sort | head -30 | paste -sd ',' - | sed 's/,/, /g'
}
[ "$N_FAILED" -eq 0 ] || echo "Kept, their page failed to load this run: $(list '^failed$')"
[ "$N_UNNAMED" -eq 0 ] || echo "Kept, missing on a night with failures the log doesn't tie to a bill: $(list '^unnamed$')"
[ "$N_MISSING" -eq 0 ] || echo "Kept, missing from 1 or 2 qualifying complete scrapes in a row: $(list '^missing$')"
[ "$N_HELD" -eq 0 ] || echo "Kept from an earlier copy (not in this held scrape): $(list '^held$')"
[ "$N_GONE" -eq 0 ] || echo "Gone (missing from ${GONE_AT} complete scrapes in a row with every failed page named), removed: $(list '^gone$')"
echo "merged (${MODE}): ${N_FRESH} fresh, ${N_KEPT} kept from an earlier copy (${N_FAILED} failed to load, ${N_MISSING} missing 1-2 times, ${N_UNNAMED} kept on a night with unnamed failures, ${N_HELD} held), ${N_GONE} gone, ${N_REMOVED} files removed"
