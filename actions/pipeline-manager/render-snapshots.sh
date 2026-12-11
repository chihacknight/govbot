#!/bin/bash
# Snapshots for pipeline-manager: every session pair in jurisdictions.yml, rendered by
# jurisdictions.py, and the P2P work list (work_list.py) from volunteers.yml and from the example. Verified in CI by scripts/verify-snapshots.sh (git diff against the
# committed snapshots).
set -e

output_dir="./__snapshots__"
mkdir -p "$output_dir"
rm -rf "$output_dir/jurisdictions"
python3 jurisdictions.py render -o "$output_dir/jurisdictions" > /dev/null
echo "✓ Rendered session pairs into $output_dir/jurisdictions"
rm -rf "$output_dir/work"
mkdir -p "$output_dir/work"
python3 work_list.py build --now 2026-12-05T00:00:00Z -o "$output_dir/work/work.json" 2> /dev/null
python3 work_list.py build --now 2026-12-05T00:00:00Z -v volunteers.example.yml -o "$output_dir/work/example.json" 2> /dev/null
echo "✓ Built the P2P work lists into $output_dir/work"
