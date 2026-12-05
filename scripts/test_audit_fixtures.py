"""The Desktop fixtures for `govbot reps` / `govbot audit` must satisfy the published schemas."""
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

try:
    import jsonschema
except ImportError:  # CI images without it skip rather than fail
    jsonschema = None


@unittest.skipIf(jsonschema is None, "jsonschema not installed")
class AuditFixtures(unittest.TestCase):
    def check(self, name):
        schema = json.loads((ROOT / "schemas" / f"govbot.{name}.schema.json").read_text())
        fixture = json.loads((ROOT / "apps/desktop/tests/fixtures/audit" / f"{name}.il.json").read_text())
        jsonschema.Draft7Validator(schema).validate(fixture)

    def test_reps_fixture_matches_schema(self):
        self.check("reps")

    def test_audit_fixture_matches_schema(self):
        self.check("audit")


if __name__ == "__main__":
    unittest.main()
