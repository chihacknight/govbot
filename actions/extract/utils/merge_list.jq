# The merge of .windycivi/originals_too_big.jsonl when a save meets the server's (actions/extract/utils/too_big.py):
# jq -c -s -f merge_list.jq <our side> <their side>. The list is only ever added to, so the merge is the union of
# both sides' lines: one line per (bill, url, sha256, path), the one with a verified copy (kept_at) where either
# side has it, in the order they were seen (seen_at; ours first on a tie). Used by actions/extract/scripts/save.sh
# and actions/format/commit_and_push.sh.
def kept: (.kept_at != null) and (.kept_sha256_verified == true);
reduce .[] as $e ({order: [], by: {}};
  ($e | [.bill, .url, .sha256, .path] | tojson) as $k
  | if .by[$k] == null then .order += [$k] | .by[$k] = $e
    elif (.by[$k] | kept | not) and ($e | kept) then .by[$k] = $e
    else . end)
| [.order[] as $k | .by[$k]] | sort_by(.seen_at) | .[]
