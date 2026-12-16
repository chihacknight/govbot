#!/usr/bin/env python3
"""Smoke test for daily-scraper-error-digest.py: main() runs end to end and writes its
report, offline (GitHub reads stubbed). It crashed on every run from #328 (2026-11-27) to
2026-12-15 on a name left over from before the repo reorg, and nothing noticed for 18 days.

    python3 actions/openstates-scrape-audits/test_daily_digest.py
"""
import importlib.util
import contextlib
import io
import sys
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load_digest():
    spec = importlib.util.spec_from_file_location("digest", HERE / "daily-scraper-error-digest.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class MainRuns(unittest.TestCase):
    def test_main_writes_a_report_with_each_finding(self):
        digest = load_digest()
        today = datetime.now(timezone.utc).strftime("%Y-%m-%d")
        history = {today: {"failure_type": "S6_VALIDATION", "error_summary": "report = do_update(args, other, juris)",
                           "sample_warnings": [], "warning_count": 0, "error_count": 3}}
        digest.load_active_scrapers = lambda: [("gu-38th", "scrapers/gu-38th-scraper"), ("nc-2025", "scrapers/nc-2025-scraper")]
        digest.fetch_raw_json = lambda org, repo, path: history if repo == "gu-38th-scraper" else None
        digest._github_api_get = lambda url: (
            {"workflow_runs": [{"status": "completed", "conclusion": "timed_out", "html_url": "https://x/run/1"}]}
            if "nc-2025" in url else None)
        with tempfile.TemporaryDirectory() as tmp:
            report_file = Path(tmp) / "report.md"
            argv = sys.argv
            sys.argv = ["digest", "--report-file", str(report_file)]
            try:
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    digest.main()
            finally:
                sys.argv = argv
            report = report_file.read_text()
        self.assertIn("Checked 2 active scrapers: gu-38th, nc-2025", report)
        self.assertIn("**gu-38th**", report)
        self.assertIn("`S6_VALIDATION`", report)
        self.assertIn("**nc-2025**: timed_out", report)


if __name__ == "__main__":
    unittest.main()
