#!/usr/bin/env python3
"""Guard for the generated Catalog page (docs/src/catalog/index.md).

The page is generated from Govbot's session list and refreshed every Monday; the generator is not in
this repo. Parts of the page head were written by hand in a PR (#583). The next refresh rewrites the
file from the generator's template, so if the template lacks them they vanish silently. This test
fails the refresh PR instead, so someone adds the text to the generator before merging.

If it fails after a refresh: copy the intro paragraph, the "Rules we build by" heading and list from
the previous version of index.md (git show HEAD~1:docs/src/catalog/index.md) into the generator's
page-head template. Do not just edit this test."""

import sys
from pathlib import Path

PAGE = Path(__file__).resolve().parent.parent / "docs" / "src" / "catalog" / "index.md"

MUST_HAVE = [
    "Rules we build by",
    "The legislature's own record is the only source.",
    "Never delete; keep every original we fetch.",
    "documents a bill only links to (committee reports, vote PDFs and the like) aren't saved yet",
    "Name every gap, in public.",
    "Silence never means",
    "One list of sessions feeds everything",
    'href="https://github.com/govbot-archive"',
    "If a problem isn't listed, we haven't found it yet.",
]


def run():
    text = PAGE.read_text(encoding="utf-8")
    head = text.split('<p class="cat-asof">')[0]
    missing = [m for m in MUST_HAVE if m not in head]
    assert not missing, (
        "the Catalog page head lost hand-written text (a generator refresh dropped it?): "
        + "; ".join(missing)
        + ". Put it in the generator's template; see scripts/test_catalog_page.py."
    )


def test_catalog_page_head_keeps_its_intro_and_rules():
    run()


if __name__ == "__main__":
    run()
    print("ok")
    sys.exit(0)
