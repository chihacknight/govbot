#!/usr/bin/env python3
"""Offline tests for data_fingerprint.py: what changes the fingerprint, and what must not."""
import datetime as dt
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import data_fingerprint as m  # noqa: E402


def make_root(tmp, text="a"):
    for n in m.INPUT_FILES:
        p = Path(tmp) / n
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text + n)
    return tmp


def test_all():
    with tempfile.TemporaryDirectory() as tmp:
        root = make_root(tmp)
        day = dt.date(2026, 12, 4)
        heads = {"o/a": "1" * 40, "o/b": "2" * 40}
        fp = lambda h=None, r=root, d=day, workers=1: m.compute(r, ["o/a", "o/b"], lambda repo: (h or heads)[repo], d, workers)
        a, miss = fp()
        assert a and not miss and a == fp()[0], "same inputs, same fingerprint"
        assert fp({**heads, "o/b": "3" * 40})[0] != a, "a new commit in any data repo changes it"
        assert fp(d=dt.date(2026, 12, 5))[0] != a, "a new day changes it"
        (Path(root) / m.INPUT_FILES[0]).write_text("edited")
        assert fp()[0] != a, "editing a pipeline script changes it"
        assert m.compute(root, ["o/a", "o/b"], lambda r: None if r == "o/b" else "1" * 40, day, 1) == (None, ["o/b"]), \
            "an unreadable repo means no fingerprint (full build)"
    # the real repo list resolves and is the set govbot clone fetches
    repos = m.data_repos()
    assert len(repos) > 50 and all("/" in r for r in repos) and repos == sorted(set(repos))
    print("ok - data_fingerprint: all assertions passed")


if __name__ == "__main__":
    test_all()
