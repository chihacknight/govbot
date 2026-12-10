#!/bin/bash
# Snapshots for the state auditor: the messages it would have posted on real days, replayed from
# fixtures/history.json (runs 2026-09-25 → 12-05). Verified in CI by
# scripts/verify-snapshots.sh (git diff against the committed snapshots).
#   10-05  VI and PA reach "needs you" (third stale run)
#   11-01  the Oct–Nov outage: one fleet item, and each state's own (logs unread: not a confirmed cause)
#   11-29  a Sunday: the weekly summary
#   12-04  DC's three fallbacks; the day GitHub dropped for every repo
set -e
cd "$(dirname "$0")"
mkdir -p __snapshots__
python3 - <<'PY'
import datetime as dt, json, yaml
from replay import render_days
history = json.load(open("fixtures/history.json"))
settings = yaml.safe_load(open("audit-settings.example.yml"))
render_days(history, settings, dt.date(2026, 10, 2), dt.date(2026, 12, 5),
            {"2026-10-05", "2026-11-01", "2026-11-29", "2026-12-04"}, "__snapshots__",
            since="2026-10-02T00:00:00Z")
PY
echo "✓ Rendered the replayed messages into __snapshots__"
