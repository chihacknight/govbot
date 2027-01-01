"""The manifests of For You and Explore (apps/desktop/dashboards/builtin/*.json).

They are compiled into the app and read by `catalogs::built_in`. They follow the folder manifest's
rules (schemas/govbot.dashboard.schema.json) except where a built-in is different on purpose: its
id and name are the reserved ones, its entry is "built-in", and it may name the family
`legislation-*` (with `"of": "location"`). This test holds them to that, so a typo in one does not
ship.
"""

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BUILTIN = ROOT / "apps" / "desktop" / "dashboards" / "builtin"
CATALOGS = {d["identifier"] for d in json.loads((ROOT / "catalogs" / "data.json").read_text(encoding="utf-8"))["dataset"]}
SCHEMA = json.loads((ROOT / "schemas" / "govbot.dashboard.schema.json").read_text(encoding="utf-8"))
ALLOWED = set(SCHEMA["properties"])


class BuiltIns(unittest.TestCase):
    def manifests(self):
        found = sorted(BUILTIN.glob("*.json"))
        self.assertEqual([p.stem for p in found], ["explore", "for-you"])
        return [(p, json.loads(p.read_text(encoding="utf-8"))) for p in found]

    def test_fields_and_names(self):
        for path, m in self.manifests():
            with self.subTest(path.name):
                self.assertTrue(set(SCHEMA["required"]) <= set(m), "a required field is missing")
                self.assertTrue(set(m) <= ALLOWED, f"unknown fields: {set(m) - ALLOWED}")
                self.assertEqual(m["id"], path.stem)
                self.assertIn(m["id"], ["for-you", "explore"])
                self.assertTrue(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", m["version"]))
                self.assertEqual(m["entry"], "built-in")
                self.assertEqual(m["bridge"], 1)
                self.assertTrue(0 < len(m["name"]) <= 40)
                self.assertTrue(0 < len(m["description"]) <= 200)
                self.assertTrue(set(m.get("listens", [])) <= {"location", "issues"})
                self.assertEqual(len(set(m.get("listens", []))), len(m.get("listens", [])))

    def test_catalogs_exist_and_the_family_is_only_what_a_built_in_may_use(self):
        for path, m in self.manifests():
            with self.subTest(path.name):
                seen = set()
                for c in m["catalogs"]:
                    self.assertTrue(set(c) <= {"id", "required", "of"}, c)
                    self.assertIsInstance(c["required"], bool)
                    self.assertNotIn(c["id"], seen, "a catalog is named twice")
                    seen.add(c["id"])
                    if c["id"] == "legislation-*":
                        self.assertIn(c.get("of", "any"), ["location", "any"])
                        self.assertTrue(any(i.startswith("legislation-") for i in CATALOGS))
                    else:
                        self.assertNotIn("of", c)
                        self.assertIn(c["id"], CATALOGS, f"{c['id']} is not in catalogs/data.json")

    def test_a_built_in_needs_at_least_one_required_catalog(self):
        for path, m in self.manifests():
            with self.subTest(path.name):
                self.assertTrue(any(c["required"] for c in m["catalogs"]))


if __name__ == "__main__":
    unittest.main()
