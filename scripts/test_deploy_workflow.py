#!/usr/bin/env python3
"""Offline test of deploy-docs.yml's skip-the-bill-build decision, by running its real shell steps.

The "Check whether the bill data changed" and "Record the bill data fingerprint" steps are lifted
out of the workflow file and run with bash in a scratch checkout, with a stand-in for
scripts/data_fingerprint.py whose fingerprint comes from $FP. The `if:` of the record step is
evaluated by a tiny matcher for the `steps.X.outputs.Y == 'V'` terms it uses.
"""
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
STEPS = {s.get("id") or s.get("name", s.get("uses")): s for s in yaml.safe_load((ROOT / ".github/workflows/deploy-docs.yml").read_text())["jobs"]["build"]["steps"]}
FAKE_FP = ("import os, sys\nfrom pathlib import Path\n"
           "p = Path(sys.argv[sys.argv.index('--write') + 1]); p.parent.mkdir(parents=True, exist_ok=True)\n"
           "p.write_text(os.environ['FP'] + '\\n'); print(os.environ['FP'])\n")


def run_step(step, cwd, env, outputs):
    script = step["run"].replace("${{ github.event_name }}", env["EVENT"]).replace("pip install -q -r scripts/requirements.txt", "true")
    out = Path(cwd) / "gh_output"
    out.write_text("")
    subprocess.run(["bash", "-c", script], cwd=cwd, env={**os.environ, **env, "GITHUB_OUTPUT": str(out), "GITHUB_STEP_SUMMARY": str(Path(cwd) / "summary")}, check=True,
                   capture_output=True)
    return dict(line.split("=", 1) for line in out.read_text().split())


def condition(expr, outputs):
    """Evaluate `steps.a.outputs.b == 'v' && ...` against {step: {output: value}}."""
    for step, key, val in re.findall(r"steps\.(\w+)\.outputs\.(\w+) == '(\w+)'", expr):
        if outputs.get(step, {}).get(key) != val:
            return False
    return True


def one_run(cwd, event, fp, build_ok, chi_ok, data_bytes=200000):
    """One full-refresh run: returns True when the bill build ran, and whether the fingerprint got recorded."""
    cwd = Path(cwd)
    (cwd / "scripts").mkdir(exist_ok=True)
    (cwd / "scripts/data_fingerprint.py").write_text(FAKE_FP)
    (cwd / "docs/src/dashboard").mkdir(parents=True, exist_ok=True)
    (cwd / "docs/src/dashboard/data.json").write_text("x" * data_bytes)   # the restored cache copy
    env = {"EVENT": event, "FP": fp}
    outputs = {"fp": run_step(STEPS["fp"], cwd, env, {})}
    built = outputs["fp"]["bills"] == "true"
    if built:
        outputs["build"] = {"ok": "1" if build_ok else "0"}
        outputs["chi"] = {"ok": "1" if chi_ok else "0"}
        rec = STEPS["Record the bill data fingerprint"]
        if condition(rec["if"], outputs):
            run_step(rec, cwd, env, outputs)
    return built, (cwd / ".build-state/data-fingerprint").is_file() and (cwd / ".build-state/data-fingerprint").read_text().strip()


def test_all():
    with tempfile.TemporaryDirectory() as tmp:
        # first ever run: nothing recorded -> build; everything fine -> recorded
        assert one_run(tmp, "schedule", "A", True, True) == (True, "A")
        # same inputs again -> skipped, record untouched
        assert one_run(tmp, "schedule", "A", True, True) == (False, "A")
        # a data repo moved -> rebuild and re-record
        assert one_run(tmp, "schedule", "B", True, True) == (True, "B")
        # a manual run always rebuilds
        assert one_run(tmp, "workflow_dispatch", "B", True, True) == (True, "B")
        # soft failure (clone/tag/build fell back): not recorded, and the old fingerprint is gone ...
        assert one_run(tmp, "schedule", "C", False, True) == (True, False)
        # ... so the same inputs rebuild instead of skipping
        assert one_run(tmp, "schedule", "C", True, True) == (True, "C")
        # Chicago down: not recorded either, next run retries
        assert one_run(tmp, "schedule", "D", True, False) == (True, False)
        assert one_run(tmp, "schedule", "D", True, True) == (True, "D")
        # a too-small restored data.json is never reused
        assert one_run(tmp, "schedule", "D", True, True, data_bytes=10)[0] is True
        # a pending file left by an earlier run cannot be promoted when the fingerprint script fails
        Path(tmp, ".build-state/pending-fingerprint").write_text("STALE\n")
        Path(tmp, "scripts/data_fingerprint.py").write_text("import sys; sys.exit(3)\n")
        env = {"EVENT": "schedule", "FP": "x"}
        assert run_step(STEPS["fp"], tmp, env, {})["bills"] == "true"
        assert not Path(tmp, ".build-state/pending-fingerprint").exists()
    print("ok - deploy workflow: decision logic")


if __name__ == "__main__":
    test_all()
