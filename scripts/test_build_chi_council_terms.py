"""Tests for build_chi_council.py's one folder per council term: python3 -m pytest scripts/test_build_chi_council_terms.py"""
import contextlib
import io
import json
import sqlite3
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_chi_council as m  # noqa: E402

from test_build_chi_council import SCHEMA  # noqa: E402


def test_every_term_from_2023_on_gets_its_own_folder(monkeypatch):
    """DataMade's "2027" (the council seated in May 2027) is built next to "2023" as soon as it has
    bills; earlier terms and a session with no bills yet are not."""
    monkeypatch.delenv("GITHUB_ACTIONS", raising=False)  # the plain form here; the Actions form below
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        db = sqlite3.connect(t / "c.db")
        db.executescript(SCHEMA)
        db.executescript("""
insert into legislativesession(id, identifier) values ('s19','2019'),('s23','2023'),('s27','2027'),('s31','2031'),('sx','special-2025');
-- Not years either: one dated before 2023 by its start, one by its name, one dated in 2026, one with no date at all.
insert into legislativesession values ('so','special','2012-03-01'),('sn','special-2019',null),('sd','extra','2026-02-02'),('sq','mystery',null);
insert into bill values ('b19','O2019-1','Old','[]','[]','o','s19','{}'),('b23','O2026-1','This term','[]','[]','o','s23','{}'),
  ('b27','O2027-1','Next term','[]','[]','o','s27','{}'),('bx','R2025-1','Odd','[]','[]','o','sx','{}'),
  ('bo','R2012-1','Old','[]','[]','o','so','{}'),('bn','R2019-1','Old','[]','[]','o','sn','{}'),('bd','R2026-1','New','[]','[]','o','sd','{}'),('bq','R0-1','?','[]','[]','o','sq','{}');
insert into billsource values ('x1','web','https://chicago.legistar.com/1','b23'),('x2','web','https://chicago.legistar.com/2','b27');
""")
        db.commit()
        db.close()
        assert m.session_folder("2023") == "2023-2027" and m.session_folder("2027") == "2027-2031" and m.session_folder("x") == "x"
        assert m.sessions_from(t / "c.db") == ["2023", "2027"], "2031 has no bills yet; 2019 is before 2023"
        # Only those from --from-session on (or undated) are warned about.
        assert m.not_years(t / "c.db") == ["extra", "mystery", "special-2025"]
        assert m.not_years(t / "c.db", "2011") == ["extra", "mystery", "special", "special-2019", "special-2025"]
        out = t / "out"
        with contextlib.redirect_stdout(io.StringIO()) as so, contextlib.redirect_stderr(io.StringIO()) as se:
            assert m.main(["--db", str(t / "c.db"), "--out", str(out)]) == 0
        printed = so.getvalue()
        assert "warning: DataMade's legislative session 'special-2025' has bills but isn't named by a year" in se.getvalue(), se.getvalue()
        assert "'special'" not in se.getvalue() and "'special-2019'" not in se.getvalue(), se.getvalue()
        sessions = out / "country:us/state:il/place:chicago/sessions"
        assert sorted(p.name for p in sessions.iterdir()) == ["2023-2027", "2027-2031"]
        meta = json.loads((sessions / "2027-2031/bills/O2027-1/metadata.json").read_text())
        assert meta["legislative_session"] == "2027-2031" and meta["title"] == "Next term"
        assert (out / "README.md").read_text().startswith("# Chicago City Council, 2023-2027 and 2027-2031 terms")
        # Per term, each with its own voter-id counts.
        assert "2023-2027: 1 bills; voter ids filled by name: 0" in printed and "2027-2031: 1 bills; voter ids" in printed, printed
        # In GitHub Actions the same warning is a workflow command the run shows.
        monkeypatch.setenv("GITHUB_ACTIONS", "true")
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as se:
            assert m.main(["--db", str(t / "c.db"), "--out", str(t / "out-actions")]) == 0
        assert "::warning title=Chicago council build::DataMade's legislative session 'special-2025' has bills" in se.getvalue(), se.getvalue()
        monkeypatch.delenv("GITHUB_ACTIONS")
        # One session alone, as before.
        one = t / "one"
        assert m.main(["--db", str(t / "c.db"), "--out", str(one), "--db-session", "2023"]) == 0
        assert [p.name for p in (one / "country:us/state:il/place:chicago/sessions").iterdir()] == ["2023-2027"]


def test_in_github_actions_the_warning_is_a_workflow_command(monkeypatch, capsys):
    monkeypatch.setenv("GITHUB_ACTIONS", "true")
    m.warn("session 'x%\n::error::y' skipped")
    assert capsys.readouterr().err == "::warning title=Chicago council build::session 'x%25%0A::error::y' skipped\n"
