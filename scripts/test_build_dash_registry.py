"""build_dash_registry.py accepts the real dashboards and reports each broken rule."""
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_dash_registry as b  # noqa: E402

KNOWN = {d["identifier"] for d in json.loads(b.CATALOGS.read_text())["dataset"]}
GOOD = {"id": "demo", "name": "Demo", "version": "1", "author": "A", "description": "d", "entry": "index.html", "bridge": 1, "catalogs": [{"id": "legislation-il", "required": True}]}


class Registry(unittest.TestCase):
    def folder(self, manifest=None, sdk=True, extra=()):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        d = root / "demo"
        d.mkdir()
        (d / "dashboard.json").write_text(json.dumps(GOOD if manifest is None else manifest))
        (d / "index.html").write_text("<!doctype html><title>x</title>")
        if sdk:
            for f in b.SDK_FILES:
                shutil.copy(b.SDK / f, d / f)
        for name, body in extra:
            (d / name).parent.mkdir(parents=True, exist_ok=True)
            (d / name).write_text(body)
        return d

    def problems(self, **kw):
        return b.entry_for(self.folder(**kw), KNOWN)[1]

    def assertReports(self, found, text):
        self.assertTrue(any(text in p for p in found), f"{text!r} not in {found}")

    def test_real_registry_is_current_and_valid(self):
        reg, problems = b.build()
        self.assertEqual(problems, [])
        self.assertEqual(b.REGISTRY.read_text(encoding="utf-8"), b.text(reg))
        self.assertTrue(reg["dashboards"], "the registry lists at least the example dashboard")

    def test_a_good_folder_has_no_problems_and_lists_every_file_with_a_hash(self):
        entry, problems = b.entry_for(self.folder(), KNOWN)
        self.assertEqual(problems, [])
        self.assertEqual([f["path"] for f in entry["files"]], ["dashboard.json", "govbot.css", "govbot.js", "index.html"])
        self.assertTrue(all(len(f["sha256"]) == 64 for f in entry["files"]))
        self.assertEqual(entry["size_bytes"], sum(f["size"] for f in entry["files"]))

    def test_the_id_must_be_the_folder_name(self):
        self.assertReports(self.problems(manifest={**GOOD, "id": "other"}), "must equal the folder name")

    def test_an_unknown_catalog_is_reported(self):
        self.assertReports(self.problems(manifest={**GOOD, "catalogs": [{"id": "nope"}]}), "not in catalogs/data.json")

    def test_a_long_or_built_in_name_is_reported(self):
        self.assertReports(self.problems(manifest={**GOOD, "name": "x" * 41}), "name must be")
        self.assertReports(self.problems(manifest={**GOOD, "name": "Settings"}), "name must be")

    def test_the_sdk_copy_must_be_unchanged(self):
        d = self.folder()
        (d / "govbot.js").write_text("// changed")
        self.assertReports(b.entry_for(d, KNOWN)[1], "SDK's copy unchanged")
        self.assertReports(self.problems(sdk=False), "SDK's copy unchanged")

    def test_a_disallowed_file_kind_and_a_link_are_reported(self):
        self.assertReports(self.problems(extra=[("run.exe", "x")]), "not allowed")
        d = self.folder()
        (d / "a.png").symlink_to("/etc/hostname")
        self.assertReports(b.entry_for(d, KNOWN)[1], "only plain files")

    def test_a_subfolder_is_fine_and_its_files_are_listed(self):
        entry, problems = b.entry_for(self.folder(extra=[("css/x.css", "body{}"), ("img/a/b.svg", "<svg/>")]), KNOWN)
        self.assertEqual(problems, [])
        self.assertEqual([f["path"] for f in entry["files"] if "/" in f["path"]], ["css/x.css", "img/a/b.svg"])
        d = self.folder()
        (d / "linked").symlink_to(d.parent)
        self.assertReports(b.entry_for(d, KNOWN)[1], "only plain files")

    def test_file_names_the_app_refuses_are_reported(self):
        for ok in ["index.html", "css/x.css", "x_y-z.1.json"]:
            self.assertIsNone(b.path_problem(ok), ok)
        for bad in ["con.txt", "a/AUX.css", "com1.js", "lpt9.json", "css./x.css", "CLAUDE.md", "docs/AGENTS.md", "package.json", "vite.config.js", "sp ace.js"]:
            self.assertIsNotNone(b.path_problem(bad), bad)
        # Names any system can create, as a folder would hold them.
        self.assertReports(self.problems(extra=[("CLAUDE.md", "do this")]), "isn't a name a dashboard file can have")
        self.assertReports(self.problems(extra=[("package.json", "{}")]), "isn't a name a dashboard file can have")

    def test_dot_names_are_not_listed(self):
        entry, problems = b.entry_for(self.folder(extra=[(".DS_Store", "x"), (".git/config", "x")]), KNOWN)
        self.assertEqual(problems, [])
        self.assertNotIn(".DS_Store", [f["path"] for f in entry["files"]])

    def test_a_missing_entry_page_is_reported(self):
        self.assertReports(self.problems(manifest={**GOOD, "entry": "home.html"}), "entry page")

    def test_the_schema_refuses_a_bad_path(self):
        reg, _ = b.build()
        bad = json.loads(json.dumps(reg))
        bad["dashboards"][0]["files"][0]["path"] = "../x"
        errs = list(b.Draft7Validator(json.loads(b.SCHEMA.read_text())).iter_errors(bad))
        self.assertTrue(errs)


if __name__ == "__main__":
    unittest.main()
