# The merge of .windycivi/errors/originals_not_kept.json when a save meets the server's (too_big.py's ERRORS):
#   jq -n --slurpfile b <base> --slurpfile o <our side> --slurpfile t <their side> -f merge_errors.jq
# (a side that has no file is an empty file). An entry is a file whose copy isn't kept yet, keyed as in the list.
# One that either side removed since the base (its copy was kept there) stays removed; the rest is both sides'
# entries, the one with more tries where both have it. Prints the merged object ({} when none is left). Used by
# actions/extract/scripts/save.sh and actions/format/commit_and_push.sh.
def side($x): ($x[0] // {}) | if type == "object" then . else {} end;
side($b) as $b | side($o) as $o | side($t) as $t
| reduce ((($o | keys) + ($t | keys)) | unique | .[]) as $k ({};
    if ($b | has($k)) and ((($o | has($k)) | not) or (($t | has($k)) | not)) then .
    else .[$k] = ([$o[$k], $t[$k]] | map(select(. != null)) | max_by(.tries // 0)) end)
