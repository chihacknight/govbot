"""Tests for check_chi_alders.py: run with python3 -m pytest scripts/test_check_chi_alders.py"""
import json
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import check_chi_alders as m  # noqa: E402


def person(ward, name, given, family):
    return {"ocd_person": f"ocd-person/{ward}", "name": name, "given": given, "family": family, "chamber": "legislature", "district": str(ward)}


ROSTER = {"schema": 1, "state": "chi", "people": [
    person(19, "Matthew J. O’Shea", "Matthew J.", "O’Shea"),
    person(27, "Walter R. Burnett", "Walter R.", "Burnett"),
    person(31, "Felix Cardona Jr.", "Felix", "Cardona Jr."),
    person(33, "Rossana Rodriguez Sanchez", "Rossana", "Rodriguez Sanchez"),
    person(42, "Brendan Reilly", "Brendan", "Reilly"),
]}


def test_the_same_people_written_differently_agree():
    portal = [{"ward": "19", "alderman": "O'Shea, Matthew J."}, {"ward": "27", "alderman": "Burnett, Walter Redmond"},
              {"ward": "31", "alderman": "Cardona, Jr., Felix"}, {"ward": "33", "alderman": "Rodriguez Sánchez, Rossana"},
              {"ward": "42", "alderman": "Reilly, Brendan"}]
    assert m.compare(ROSTER, portal) == []


def test_a_new_alderperson_or_a_missing_ward_is_reported():
    portal = [{"ward": "19", "alderman": "O'Shea, Matthew J."}, {"ward": "27", "alderman": "Burnett, Walter R."},
              {"ward": "31", "alderman": "Cardona, Jr., Felix"}, {"ward": "33", "alderman": "Rodriguez Sanchez, Rossana"},
              {"ward": "42", "alderman": "Ward, Wanda"}, {"ward": "50", "alderman": "Silverstein, Debra L."}]
    assert m.compare(ROSTER, portal) == [
        "Ward 42: the roster has Brendan Reilly; the city lists Ward, Wanda",
        "Ward 50: the city lists Silverstein, Debra L.; the roster has no one",
    ]
    # Same family name, another first name: a different person (Burnett Jr. and his son share one).
    assert m.compare({"people": [person(27, "Ann Burnett", "Ann", "Burnett")]}, [{"ward": "27", "alderman": "Burnett, Walter R."}]) != []


def test_the_shared_name_cases_hold():
    """The same cases as govbot's `roster --check-city` (actions/govbot/src/city_check.rs), so the two can't drift."""
    cases = json.loads((Path(__file__).parent.parent / "actions/govbot/tests/fixtures/chi-name-cases.json").read_text(encoding="utf-8"))
    assert len(cases) >= 8
    for c in cases:
        assert (m.key(c["roster_family"], c["roster_given"]) == m.portal_key(c["city"])) == c["same"], c["why"]


def test_a_name_cannot_end_the_warning_or_start_another():
    assert m.gh_escape("Ward 1: Ann%\r\n::error::x") == "Ward 1: Ann%25%0D%0A::error::x"


def test_the_command_reports_and_never_fails_on_a_difference():
    with tempfile.TemporaryDirectory() as t:
        t = Path(t)
        roster = {"people": [person(w, f"Ann Alder{w}", "Ann", f"Alder{w}") for w in range(1, 51)]}
        portal = [{"ward": str(w), "alderman": f"Alder{w}, Ann"} for w in range(1, 51)]
        portal[41] = {"ward": "42", "alderman": "Other, Otto"}
        (t / "r.json").write_text(json.dumps(roster))
        (t / "p.json").write_text(json.dumps(portal))
        env = {"PATH": "/usr/bin:/bin"}
        run = subprocess.run([sys.executable, str(Path(m.__file__)), "--roster", str(t / "r.json"), "--portal", str(t / "p.json")],
                             capture_output=True, text=True, env=env)
        assert run.returncode == 0 and "Ward 42: the roster has Ann Alder42; the city lists Other, Otto" in run.stdout
        assert "1 ward(s) differ" in run.stdout
        assert json.loads((t / "r.json").read_text()) == roster, "never edits the roster"
        (t / "p.json").write_text(json.dumps(portal[:49]))
        run = subprocess.run([sys.executable, str(Path(m.__file__)), "--roster", str(t / "r.json"), "--portal", str(t / "p.json")],
                             capture_output=True, text=True, env=env)
        assert run.returncode == 2, "a short city list is an error, not 49 differences"
