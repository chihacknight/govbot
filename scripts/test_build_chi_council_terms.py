"""Tests for build_chi_council.py's one folder per council term: python3 -m pytest scripts/test_build_chi_council_terms.py"""
import json
import sqlite3
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_chi_council as m  # noqa: E402

from test_build_chi_council import SCHEMA  # noqa: E402


def test_every_term_from_2023_on_gets_its_own_folder():
    """DataMade's "2027" (the council seated in May 2027) is built next to "2023" as soon as it has
    bills; earlier terms and a session with no bills yet are not."""
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        db = sqlite3.connect(t / "c.db")
        db.executescript(SCHEMA)
        db.executescript("""
insert into legislativesession values ('s19','2019'),('s23','2023'),('s27','2027'),('s31','2031');
insert into bill values ('b19','O2019-1','Old','[]','[]','o','s19','{}'),('b23','O2026-1','This term','[]','[]','o','s23','{}'),
  ('b27','O2027-1','Next term','[]','[]','o','s27','{}');
insert into billsource values ('x1','web','https://chicago.legistar.com/1','b23'),('x2','web','https://chicago.legistar.com/2','b27');
""")
        db.commit()
        db.close()
        assert m.session_folder("2023") == "2023-2027" and m.session_folder("2027") == "2027-2031" and m.session_folder("x") == "x"
        assert m.sessions_from(t / "c.db") == ["2023", "2027"], "2031 has no bills yet; 2019 is before 2023"
        out = t / "out"
        assert m.main(["--db", str(t / "c.db"), "--out", str(out)]) == 0
        sessions = out / "country:us/state:il/place:chicago/sessions"
        assert sorted(p.name for p in sessions.iterdir()) == ["2023-2027", "2027-2031"]
        meta = json.loads((sessions / "2027-2031/bills/O2027-1/metadata.json").read_text())
        assert meta["legislative_session"] == "2027-2031" and meta["title"] == "Next term"
        assert (out / "README.md").read_text().startswith("# Chicago City Council, 2023-2027 and 2027-2031 terms")
        # One session alone, as before.
        one = t / "one"
        assert m.main(["--db", str(t / "c.db"), "--out", str(one), "--db-session", "2023"]) == 0
        assert [p.name for p in (one / "country:us/state:il/place:chicago/sessions").iterdir()] == ["2023-2027"]
