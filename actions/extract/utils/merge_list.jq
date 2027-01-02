# The merge of .windycivi/originals_too_big.jsonl when a save meets the server's (actions/extract/utils/too_big.py):
#   jq -r -n -R -f merge_list.jq <our side> <their side>   (each side ending in a newline)
# The list is only ever added to, so the merge is the union of both sides' lines: one line per (bill, url, sha256,
# path), the one with a checked copy (kept_at) where either side has it, in the order they were seen (seen_at; ours
# first on a tie). A conflict marker line (<<<<<<< , |||||||, =======, >>>>>>> ) holds no data and goes; the lines between
# markers are lines like any other. Any other line that isn't a JSON object (a cut line) is kept as it is, once,
# after the others: the save goes through, and extract and the builder go on saying it needs fixing. Used by
# actions/extract/scripts/save.sh and actions/format/commit_and_push.sh.
def kept: (.kept_at != null) and ((.kept_sha256_verified == true) or (.kept_verified_by == "sha256") or (.kept_verified_by == "size"));
reduce (inputs | select(test("\\S")) | select(test("^(<{7}|[|]{7}|={7}|>{7})( |$)") | not)) as $raw ({order: [], by: {}, bad: []};
  ($raw | try fromjson catch null) as $e
  | if ($e | type) != "object" then (if (.bad | index([$raw])) then . else .bad += [$raw] end)
    else ($e | [.bill, .url, .sha256, .path] | tojson) as $k
      | if .by[$k] == null then .order += [$k] | .by[$k] = $e
        elif (.by[$k] | kept | not) and ($e | kept) then .by[$k] = $e
        else . end
    end)
| ([.order[] as $k | .by[$k]] | sort_by(.seen_at) | .[] | tojson), .bad[]
