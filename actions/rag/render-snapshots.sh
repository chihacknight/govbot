#!/usr/bin/env bash
# Regenerates __snapshots__/: the eval over the il+usa+wy+ca corpus.
#
#   GOVBOT_DIR=~/govbot_data ./render-snapshots.sh
#   GOVBOT_DIR=~/govbot_data VECTORS=~/vectors.bin ./render-snapshots.sh    # also dense
#
# BM25 snapshots need only the clone. Dense snapshots (eval-dense-*.json) need VECTORS, a
# file made by `govbot-rag embed` from an index built exactly like this script builds its
# own (same clone, same jurisdictions, same chunk defaults), and a running Ollama with the
# model the vectors were made with. If the index differs, the run stops with a mismatch error.
#
# GOVBOT_DIR is the directory passed to `govbot clone --govbot-dir` (it contains repos/) and
# must hold il, usa, wy, and ca. The gold sets in eval/ are inputs, not regenerated here:
#   eval/gold-identifier.jsonl, eval/gold-title.jsonl   govbot-rag gold-seed --jurisdiction il usa wy ca
#   eval/gold-ca-subjects.jsonl                         govbot-rag gold-subjects --queries eval/gold-ca-subjects.tsv
# (eval/gold-handwritten* is not part of the baseline until its labels are verified.)
#
# GOVBOT (optional) is a govbot binary with `query passages`; set it to also score the Rust port
# twice: by keywords alone (eval-govbot-bm25-*.json, Phase 10b), which must equal eval-bm25-*.json
# but for the order of tied results, and hybrid (eval-govbot-hybrid-*.json, Phase 10d), to compare
# with eval-hybrid-*.json (close, not equal: govbot's vectors come from ONNX, Go's from Ollama).
# It searches GOVBOT_PARITY_DIR: a folder whose repos/ holds only the four *-legislation repos at
# the commits below, already indexed with vectors by `$GOVBOT index bills --govbot-dir <it>`. A whole data folder won't do: govbot reads a session from its newer session repo, the Go
# index from the old repo. Hard-linked copies cost no space: cp -al <data>/repos/il-legislation ...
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
  if [ -n "${VECTORS:-}" ]; then
    "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode dense --vectors "$VECTORS" \
      --gold "eval/gold-$set.jsonl" --k 10 --json > "__snapshots__/eval-dense-$set.json"
    # Hybrid at its recommended settings (see hybrid.Recommended).
    "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode hybrid --vectors "$VECTORS" \
      --gold "eval/gold-$set.jsonl" --k 10 --json > "__snapshots__/eval-hybrid-$set.json"
  fi
done

# Gold A is scoped to California (see eval.Query.Jurisdiction). Also record it unscoped, since
# a meaning-based search finds on-topic bills in other states that the labels do not credit.
"$tmp/govbot-rag" eval --index "$tmp/index.gob" --gold eval/gold-ca-subjects.jsonl --k 10 --json --ignore-scope \
  > __snapshots__/eval-bm25-ca-subjects-unscoped.json
if [ -n "${VECTORS:-}" ]; then
  "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode dense --vectors "$VECTORS" \
    --gold eval/gold-ca-subjects.jsonl --k 10 --json --ignore-scope > __snapshots__/eval-dense-ca-subjects-unscoped.json
fi
if [ -n "${VECTORS:-}" ]; then
  # The sweeps behind the recommended settings, on the scoped Gold A set.
  for fuse in doc bill; do
    "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode hybrid --vectors "$VECTORS" --fuse "$fuse" \
      --dense-weight 1 --sweep-k 2,5,10,20,40,60,100,200 --gold eval/gold-ca-subjects.jsonl --k 10 \
      > "__snapshots__/eval-hybrid-sweep-k-$fuse-ca-subjects.txt"
    "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode hybrid --vectors "$VECTORS" --fuse "$fuse" \
      --sweep-weight 1,1.5,2,3,5,10 --gold eval/gold-ca-subjects.jsonl --k 10 \
      > "__snapshots__/eval-hybrid-sweep-weight-$fuse-ca-subjects.txt"
  done
  # Hybrid without the identifier shortcut, to show what the shortcut is worth.
  "$tmp/govbot-rag" eval --index "$tmp/index.gob" --mode hybrid --vectors "$VECTORS" --no-identifier-shortcut \
    --gold eval/gold-identifier.jsonl --k 10 --json > __snapshots__/eval-hybrid-noshortcut-identifier.json
fi
if [ -n "${GOVBOT:-}" ]; then
  : "${GOVBOT_PARITY_DIR:?set GOVBOT_PARITY_DIR (see the header) to score GOVBOT}"
  # GOVBOT_EMBEDDER=none: govbot answers by keywords alone.
  for set in identifier title ca-subjects; do
    GOVBOT_EMBEDDER=none "$tmp/govbot-rag" eval --mode govbot --govbot "$GOVBOT" --govbot-dir "$GOVBOT_PARITY_DIR" \
      --gold "eval/gold-$set.jsonl" --k 10 --json > "__snapshots__/eval-govbot-bm25-$set.json"
    "$tmp/govbot-rag" eval --mode govbot --govbot "$GOVBOT" --govbot-dir "$GOVBOT_PARITY_DIR" \
      --gold "eval/gold-$set.jsonl" --k 10 --json > "__snapshots__/eval-govbot-hybrid-$set.json"
  done
  GOVBOT_EMBEDDER=none "$tmp/govbot-rag" eval --mode govbot --govbot "$GOVBOT" --govbot-dir "$GOVBOT_PARITY_DIR" \
    --gold eval/gold-ca-subjects.jsonl --k 10 --json --ignore-scope > __snapshots__/eval-govbot-bm25-ca-subjects-unscoped.json
fi
echo "wrote __snapshots__/"
