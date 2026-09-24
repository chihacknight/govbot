#!/usr/bin/env bash
# Regenerates __snapshots__/: the BM25 eval baseline over the il+usa+wy+ca corpus.
#
#   GOVBOT_DIR=~/govbot_data ./render-snapshots.sh
#
# GOVBOT_DIR is the directory passed to `govbot clone --govbot-dir` (it contains repos/) and
# must hold il, usa, wy, and ca. The gold sets in eval/ are inputs, not regenerated here:
#   eval/gold-identifier.jsonl, eval/gold-title.jsonl   govbot-rag gold-seed --jurisdiction il usa wy ca
#   eval/gold-ca-subjects.jsonl                         govbot-rag gold-subjects --queries eval/gold-ca-subjects.tsv
# (eval/gold-handwritten* is not part of the baseline until its labels are verified.)
#
# The output depends on the cloned data, so __snapshots__/eval-bm25-corpus.txt records each
# repo's commit; a diff there explains a diff in the numbers.
set -euo pipefail
cd "$(dirname "$0")"
: "${GOVBOT_DIR:?set GOVBOT_DIR to the directory containing repos/}"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

go build -o "$tmp/govbot-rag" ./cmd/govbot-rag
mkdir -p __snapshots__

{
  echo "repo commits:"
  for j in il usa wy ca; do
    printf '  %s-legislation %s\n' "$j" "$(git -C "$GOVBOT_DIR/repos/$j-legislation" rev-parse --short=12 HEAD)"
  done
  echo
  echo "index:"
  "$tmp/govbot-rag" index --govbot-dir "$GOVBOT_DIR" \
    --jurisdiction il --jurisdiction usa --jurisdiction wy --jurisdiction ca \
    --out "$tmp/index.gob" | grep -v -E '^(Build time|Index written)'
} > __snapshots__/eval-bm25-corpus.txt

for set in identifier title ca-subjects; do
  "$tmp/govbot-rag" eval --index "$tmp/index.gob" --gold "eval/gold-$set.jsonl" --k 10 --json \
    > "__snapshots__/eval-bm25-$set.json"
done
echo "wrote __snapshots__/"
