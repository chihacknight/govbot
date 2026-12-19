#!/usr/bin/env python3
"""Offline tests for generate_dcat.py: the DCAT-US 3.0 data.json each data repo publishes.

    cd actions/format && python3 test_generate_dcat.py
"""

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

import generate_dcat as G

REPO = "https://github.com/govbot-data/il-104"


class GenerateDcatTest(unittest.TestCase):
    def setUp(self):
        self.data = G.generate_dcat_data("Il Legislation", REPO, modified="2026-12-04T02:37:07Z")

    def test_has_every_mandatory_dataset_field(self):
        # DCAT-US 3.0: title and description are mandatory, and its JSON schema also
        # requires publisher; identifier and contactPoint are the ones the issue asks for.
        for field in ("title", "description", "identifier", "contactPoint", "publisher"):
            self.assertTrue(self.data.get(field), field)
        self.assertEqual(self.data["@type"], "dcat:Dataset")
        self.assertEqual(self.data["title"], "Il Legislation")
        self.assertIn("Il Legislation", self.data["description"])
        self.assertEqual(self.data["identifier"], REPO)

    def test_contact_point_is_the_project_not_a_person(self):
        contact = self.data["contactPoint"]
        self.assertEqual(contact["@type"], "vcard:Kind")
        self.assertEqual(contact["fn"], "Govbot (Chi Hack Night)")
        self.assertEqual(contact["hasEmail"], "mailto:chn.govbot@gmail.com")
        self.assertEqual(self.data["publisher"]["name"], "Chi Hack Night")

    def test_freshness(self):
        self.assertEqual(self.data["modified"], "2026-12-04T02:37:07Z")
        self.assertEqual(self.data["accrualPeriodicity"], "http://purl.org/cld/freq/daily")

    def test_modified_defaults_to_now_in_utc(self):
        modified = G.generate_dcat_data("Il Legislation", REPO)["modified"]
        self.assertRegex(modified, r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def test_description_can_be_given(self):
        data = G.generate_dcat_data("Il Legislation", REPO, description="Bills of Illinois.")
        self.assertEqual(data["description"], "Bills of Illinois.")

    def test_bill_files_distribution_keeps_the_path_pattern(self):
        # llms.txt and catalog.json send readers to distribution[0]'s ex:pathPattern.
        files = self.data["distribution"][0]
        self.assertEqual(files["@type"], "dcat:Distribution")
        self.assertEqual(files["mediaType"], "application/json")
        self.assertEqual(files["accessURL"], REPO)
        self.assertEqual(files["conformsTo"], G.DEFAULT_SCHEMA_URL)
        self.assertEqual(
            files["ex:pathPattern"],
            "country:{country_code}/state:{jurisdiction_code}/sessions/{session_id}/bills/{bill_id}/metadata.json",
        )

    def test_zip_distribution_has_a_download_url(self):
        zip_dist = self.data["distribution"][1]
        self.assertEqual(zip_dist["mediaType"], "application/zip")
        self.assertEqual(zip_dist["downloadURL"], f"{REPO}/archive/HEAD.zip")

    def test_unknown_distribution_fields_are_left_out(self):
        for dist in self.data["distribution"]:
            for field in ("byteSize", "checksum", "license"):
                self.assertNotIn(field, dist)

    def test_trailing_slash_and_non_github_urls(self):
        data = G.generate_dcat_data("Il Legislation", REPO + "/", modified="2026-12-04")
        self.assertEqual(data["identifier"], REPO)
        self.assertEqual(data["distribution"][1]["downloadURL"], f"{REPO}/archive/HEAD.zip")
        # No zip URL is guessed for a host other than GitHub.
        other = G.generate_dcat_data("Il Legislation", "https://example.org/il", modified="2026-12-04")
        self.assertEqual(len(other["distribution"]), 1)

    def test_cli_writes_data_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            subprocess.run(
                [sys.executable, str(Path(__file__).with_name("generate_dcat.py")),
                 "--repo-root", tmp, "--title", "Il Legislation", "--repo-url", REPO,
                 "--modified", "2026-12-04T02:37:07Z"],
                check=True, capture_output=True, text=True,
            )
            written = json.loads((Path(tmp) / "data.json").read_text())
        self.assertEqual(written, self.data)


if __name__ == "__main__":
    unittest.main()
