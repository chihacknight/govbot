"""check_catalogs.py accepts the real registry and reports each broken rule."""
import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_catalogs as cc  # noqa: E402

REG = cc.load_registry()
REAL = cc.load_catalog()


def by_id(cat, ident):
    return next(d for d in cat["dataset"] if d["identifier"] == ident)


class CheckCatalogs(unittest.TestCase):
    def broken(self, edit):
        cat = copy.deepcopy(REAL)
        edit(cat)
        return cc.problems(REG, cat)

    def assertReports(self, found, text):
        self.assertTrue(any(text in p for p in found), f"{text!r} not in {found}")

    def test_real_registry_passes(self):
        self.assertEqual(cc.problems(REG, REAL), [])

    def test_bad_identifier(self):
        found = self.broken(lambda c: c["dataset"][0].update(identifier="Bad_Id"))
        self.assertReports(found, "identifier must match")

    def test_duplicate_identifier(self):
        found = self.broken(lambda c: c["dataset"][1].update(identifier=c["dataset"][0]["identifier"]))
        self.assertReports(found, "duplicate identifier")

    def test_unknown_kind(self):
        found = self.broken(lambda c: c["dataset"][0]["x-govbot"].update(kind="ftp"))
        self.assertReports(found, "kind must be one of")

    def test_empty_types(self):
        found = self.broken(lambda c: c["dataset"][0]["x-govbot"].update(types=[]))
        self.assertReports(found, "types must be a non-empty list")

    def test_git_without_repos(self):
        found = self.broken(lambda c: c["dataset"][0]["x-govbot"].pop("repos"))
        self.assertReports(found, "kind git needs")

    def test_missing_legislation(self):
        found = self.broken(lambda c: c["dataset"].remove(by_id(c, "legislation-il")))
        self.assertReports(found, "missing dataset legislation-il")

    def test_needs_key_on_git(self):
        found = self.broken(lambda c: c["dataset"][0]["x-govbot"].update(needs_key="fec"))
        self.assertReports(found, "needs_key only belongs on kind live")

    def test_coverage_matches_the_repos(self):
        found = self.broken(lambda c: by_id(c, "legislation-tx")["x-govbot"].update(coverage="earlier-sessions"))
        self.assertReports(found, "legislation-tx: x-govbot.coverage must be 'current-session'")
        found = self.broken(lambda c: by_id(c, "fec-donors")["x-govbot"].update(coverage="current-session"))
        self.assertReports(found, "coverage only belongs on kind git")

    def test_legislation_for_no_jurisdiction(self):
        def add(c):
            extra = copy.deepcopy(by_id(c, "legislation-il"))
            extra["identifier"] = "legislation-zz"
            c["dataset"].append(extra)
        self.assertReports(self.broken(add), "legislation-zz: no jurisdiction 'zz'")

    def test_extra_key(self):
        found = self.broken(lambda c: c["dataset"][0]["x-govbot"].update(surprise=1))
        self.assertReports(found, "unknown keys")

    def test_schema_error(self):
        found = self.broken(lambda c: c["dataset"][0].pop("publisher"))
        self.assertReports(found, "schema $['dataset'][0]")

    def test_missing_required_id(self):
        found = self.broken(lambda c: c["dataset"].remove(by_id(c, "fec-donors")))
        self.assertReports(found, "missing required dataset fec-donors")

    def test_non_http_url(self):
        found = self.broken(lambda c: c["dataset"][0].update(landingPage="ftp://example.org"))
        self.assertReports(found, "landingPage must start with")


if __name__ == "__main__":
    unittest.main()
