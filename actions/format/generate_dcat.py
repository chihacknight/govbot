#!/usr/bin/env python3

"""
Generate a DCAT (Data Catalog Vocabulary) data.json file for a legislative data repository.

The file describes the repository as a DCAT-US 3.0 `dcat:Dataset`
(https://resources.data.gov/standards/catalog/dcat-us-3/dataset/): what it is, who to
contact, when it last changed, how often it updates, and its distributions. Fields we
can't know for a git repository (a distribution's byteSize, checksum, and license) are
left out rather than guessed.

`ex:pathPattern` on the first distribution is our own extension: `llms.txt` and
`catalog.json` point readers to it as the repository's authoritative file layout.
"""

import argparse
import json
from datetime import datetime, timezone
from pathlib import Path

DEFAULT_SCHEMA_URL = "https://raw.githubusercontent.com/windy-civi/toolkit/refs/heads/main/schemas/ocdfiles.bill.metadata.schema.json"
PATH_PATTERN = "country:{country_code}/state:{jurisdiction_code}/sessions/{session_id}/bills/{bill_id}/metadata.json"

# The project's own contact (the address in ACCESSIBILITY.md), never a person's.
CONTACT_POINT = {
    "@type": "vcard:Kind",
    "fn": "Govbot (Chi Hack Night)",
    "hasEmail": "mailto:chn.govbot@gmail.com",
}
PUBLISHER = {"@type": "org:Organization", "name": "Chi Hack Night"}

# The format action rewrites the repository after each nightly scrape that brings new data.
# Dublin Core Collection Description Frequency vocabulary, as DCAT-US 3.0 asks.
ACCRUAL_PERIODICITY = "http://purl.org/cld/freq/daily"


def default_description(title: str) -> str:
    return (
        f"{title}: one folder per bill, with the bill's metadata.json and its action and vote "
        "logs. Gathered by the Open States scrapers and formatted by Govbot (Chi Hack Night)."
    )


def generate_dcat_data(
    title: str,
    repo_url: str,
    schema_url: str = DEFAULT_SCHEMA_URL,
    description: str | None = None,
    modified: str | None = None,
) -> dict:
    """
    Generate a DCAT-US 3.0 Dataset structure.

    Args:
        title: Title of the dataset (e.g., "Illinois Legislation")
        repo_url: GitHub repository URL (e.g., "https://github.com/chn-openstates-files/il-legislation");
            also the dataset's identifier
        schema_url: URL to the JSON schema that validates the data
        description: Free-text description; defaults to one built from the title
        modified: When the data last changed (ISO 8601); defaults to now, in UTC

    Returns:
        Dictionary representing the DCAT Dataset
    """
    if modified is None:
        modified = datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    repo_url = repo_url.rstrip("/")
    distributions = [
        {
            "@type": "dcat:Distribution",
            "title": "Bill metadata files",
            "mediaType": "application/json",
            "conformsTo": schema_url,
            "accessURL": repo_url,
            "ex:pathPattern": PATH_PATTERN,
        }
    ]
    if repo_url.startswith("https://github.com/"):
        # GitHub serves the default branch as one zip; its size and checksum change with
        # every commit, so neither is given.
        distributions.append(
            {
                "@type": "dcat:Distribution",
                "title": "Whole repository (zip)",
                "mediaType": "application/zip",
                "downloadURL": f"{repo_url}/archive/HEAD.zip",
            }
        )
    return {
        "@type": "dcat:Dataset",
        "title": title,
        "description": description or default_description(title),
        "identifier": repo_url,
        "contactPoint": dict(CONTACT_POINT),
        "publisher": dict(PUBLISHER),
        "modified": modified,
        "accrualPeriodicity": ACCRUAL_PERIODICITY,
        "distribution": distributions,
    }


def main():
    parser = argparse.ArgumentParser(
        description="Generate a DCAT data.json file for a legislative data repository"
    )
    parser.add_argument(
        "--repo-root",
        required=True,
        type=Path,
        help="Root directory of the repository",
    )
    parser.add_argument(
        "--title",
        required=True,
        help="Title of the dataset (e.g., 'Illinois Legislation')",
    )
    parser.add_argument(
        "--repo-url",
        required=True,
        help="GitHub repository URL (e.g., 'https://github.com/chn-openstates-files/il-legislation')",
    )
    parser.add_argument(
        "--schema-url",
        default=DEFAULT_SCHEMA_URL,
        help="URL to the JSON schema (default: toolkit schema URL)",
    )
    parser.add_argument(
        "--description",
        help="Description of the dataset (default: one built from the title)",
    )
    parser.add_argument(
        "--modified",
        help="When the data last changed, ISO 8601 (default: now, in UTC)",
    )
    parser.add_argument(
        "--output",
        type=Path,
        help="Output file path (default: {repo-root}/data.json)",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Don't write the file, just print what would be written",
    )

    args = parser.parse_args()

    # Determine output path
    if args.output:
        output_path = args.output
    else:
        output_path = args.repo_root / "data.json"

    # Generate the DCAT data
    dcat_data = generate_dcat_data(
        title=args.title,
        repo_url=args.repo_url,
        schema_url=args.schema_url,
        description=args.description,
        modified=args.modified,
    )

    # Format as JSON
    json_output = json.dumps(dcat_data, indent=2)

    if args.dry_run:
        print(f"[DRY RUN] Would write to: {output_path}")
        print("\nContent:")
        print(json_output)
    else:
        # Write the file
        output_path.parent.mkdir(parents=True, exist_ok=True)
        output_path.write_text(json_output + "\n")
        print(f"✅ Generated DCAT data.json at: {output_path}")
        print(f"   Title: {args.title}")
        print(f"   Repo URL: {args.repo_url}")


if __name__ == "__main__":
    main()

