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

    def test_instruction_and_tool_files_are_refused(self):
        for name in ["AGENTS.md", "CLAUDE.md", "sub/claude.local.md", "GEMINI.md", "package.json", "vite.config.js", "gulpfile.js", "con.js", "a/com1.css", "LPT9.json"]:
            self.assertReports(self.problems(extra=[(name, "x")]), "not a name a dashboard file can have")
        self.assertEqual(self.problems(extra=[("notes.md", "x"), ("console.js", "x")]), [])
        # Names Windows can't hold, checked by name (a test on Windows couldn't make the files).
        for name in ["css./x.css", "a/ends.", "aux.txt", "a/PRN.css"]:
            self.assertIsNotNone(b.name_problem(name), name)

    def test_the_name_rule_is_the_same_as_the_apps(self):
        """The lists above must equal dashboards.rs's, or CI would pass what the app refuses."""
        rs = (b.ROOT / "apps" / "desktop" / "src-tauri" / "src" / "dashboards.rs").read_text(encoding="utf-8")
        import re
        names = set(re.search(r"const INSTRUCTION_NAMES: \[&str; \d+\] =\s*\[(.*?)\];", rs, re.S).group(1).replace('"', "").replace(" ", "").replace("\n", "").split(","))
        self.assertEqual(names - {""}, b.INSTRUCTION_NAMES)
        tool = re.search(r'matches!\(lower, ((?:"[^"]+"(?: \| )?)+)\)', rs).group(1)
        self.assertEqual(set(re.findall(r'"([^"]+)"', tool)), b.TOOL_FILES)
        starts = re.search(r'\[((?:"[a-z]+\.",? ?)+)\]\.iter\(\)\.any\(\|start\|', rs).group(1)
        self.assertEqual(tuple(re.findall(r'"([^"]+)"', starts)), b.TOOL_STARTS)

    def test_the_tab_name_rule_matches_the_shared_cases(self):
        """One list of names (name-rule-cases.json) is held to by the app, the MCP server, the npm tests and this builder."""
        cases = json.loads((b.ROOT / "apps" / "desktop" / "dashboards" / "name-rule-cases.json").read_text(encoding="utf-8"))
        for n in cases["refused"]:
            self.assertTrue(b.is_built_in_name(n), n)
        for n in cases["allowed"]:
            self.assertFalse(b.is_built_in_name(n), n)

    def test_the_name_fold_files_are_what_the_generator_writes(self):
        """The host, the + panel, the MCP server and this builder all read one table; none may be stale."""
        import subprocess
        r = subprocess.run([sys.executable, str(b.ROOT / "scripts" / "gen_name_fold.py"), "--check"], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)

    def test_the_name_fold_ts_copies_are_checked_without_unicode_data(self):
        """CI's Python may have other Unicode data: the TS copies must still be exactly what the JSON renders."""
        sys.path.insert(0, str(b.ROOT / "scripts"))
        import gen_name_fold as g
        table = json.loads(g.JSON_OUT.read_text(encoding="utf-8"))
        self.assertEqual(g.stale_ts(table), [])
        table["twins"] += " \u0430a"  # an edit the TS copies don't have
        self.assertEqual(len(g.stale_ts(table)), 2)
        table["twins"] = table["twins"][:-3]
        table["ignore"] = table["ignore"][:-1]
        self.assertEqual(len(g.stale_ts(table)), 2)

    def test_a_name_is_counted_as_the_app_counts_it(self):
        """Invisible characters and trimming don't count toward the 40; look-alikes of a built-in tab are refused."""
        for name, ok in [("x" * 40, True), ("x" * 40 + "\u200b\u00ad ", True), ("x" * 41, False), ("\u200b ", False), ("For\u00a0You", False), ("\u00e9" * 40, True)]:
            d = Path(tempfile.mkdtemp())
            self.addCleanup(shutil.rmtree, d, True)
            f = d / "housing"
            f.mkdir()
            (f / "index.html").write_text("<p>x</p>")
            (f / "dashboard.json").write_text(json.dumps({"id": "housing", "name": name, "version": "0.1.0", "description": "d", "entry": "index.html", "bridge": 1, "catalogs": []}))
            _, problems = b.entry_for(f, set())
            self.assertEqual(not any("name must be" in p for p in problems), ok, (name, problems))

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
