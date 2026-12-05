#!/usr/bin/env python3
"""Offline tests for build_sitemap.py — the right pages are listed, redirects and helpers are not,
and each page's <head> is finished without changing what a page already says."""

import json
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_sitemap as m  # noqa: E402


def write(base: Path, rel: str, text: str = "<html><head><title>x</title></head></html>"):
    p = base / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text, encoding="utf-8")


def run():
    with tempfile.TemporaryDirectory() as t:
        book, root = Path(t) / "book", Path(t) / "root"
        root.mkdir()
        (root / "llms.txt").write_text("# govbot\n", encoding="utf-8")
        (root / "catalog.json").write_text("{}", encoding="utf-8")
        write(book, "index.html")
        write(book, "about/index.html")
        write(book, "dashboard/legislation.html")
        write(book, "dashboard/hearings.html")
        write(book, "2025_deck.html")
        write(book, "print.html")
        write(book, "toc.html")
        write(book, "404.html")
        write(book, "dashboard/index.html", '<meta http-equiv="refresh" content="0; url=../">')
        write(book, "dashboard/illinois-elections.html", "<meta http-equiv='refresh' content='0'>")
        write(book, "dashboard/illinois-elections-v1.html", '<meta name="robots" content="noindex, follow">')
        assert m.main(["--book", str(book), "--root", str(root)]) == 0
        xml = (book / "sitemap.xml").read_text(encoding="utf-8")
        locs = [line.split("<loc>")[1].split("</loc>")[0] for line in xml.splitlines() if "<loc>" in line]
        want = [
            "https://getgovbot.org/",
            "https://getgovbot.org/2025_deck.html",
            "https://getgovbot.org/about/",
            "https://getgovbot.org/dashboard/hearings.html",
            "https://getgovbot.org/dashboard/legislation.html",
        ]
        assert locs == want, locs
        assert "lastmod" not in xml
        assert (book / "llms.txt").read_text(encoding="utf-8") == "# govbot\n"
        assert (book / "catalog.json").read_text(encoding="utf-8") == "{}"
        # No built book: a clear error, nothing written.
        assert m.main(["--book", str(Path(t) / "none"), "--root", str(root)]) == 1
    # <head> finishing: canonical, social tags, landing title and FAQ markup made from the visible questions.
    with tempfile.TemporaryDirectory() as t:
        book, root = Path(t) / "book", Path(t) / "root"
        root.mkdir()
        (root / "llms.txt").write_text("x", encoding="utf-8")
        (root / "catalog.json").write_text("{}", encoding="utf-8")
        faq = ('<div class="gl-faq">\n<details open><summary>What is Govbot?</summary><p>An <b>open</b> toolkit &amp; dataset.</p></details>\n'
               '<details><summary>Is it free?</summary><p>Yes, see <a href="x">the license ↗</a>. Use <span class="gl-mono">govbot</span>.</p></details>\n</div>')
        write(book, "index.html", '<html><head><title>Home - govbot</title><meta name="description" content="A &amp; B"></head><body>' + faq + '</body></html>')
        write(book, "about/index.html", f'<html><head><title>About - govbot</title><meta name="description" content="About it"></head><body>{faq}</body></html>')
        write(book, "download/index.html", '<html><head><title>Download - govbot</title></head></html>')
        write(book, "dashboard/hearings.html", '<html><head><title>Govbot — Hearings &amp; Comment</title><meta property="og:title" content="Have your say"><meta property="og:image" content="https://example.test/own.png"><meta name="twitter:image" content="https://example.test/own.png"><meta name="twitter:card" content="summary"><link rel="canonical" href="https://example.test/own"></head></html>')
        write(book, "dashboard/illinois-elections.html", '<html><head><title>x</title><link rel="canonical" href="https://other.test/il"><meta http-equiv="refresh" content="0"></head></html>')
        write(book, "dashboard/illinois-elections-v1.html", '<html><head><title>old</title><meta name="robots" content="noindex"></head></html>')
        assert m.main(["--book", str(book), "--root", str(root)]) == 0
        home = (book / "index.html").read_text(encoding="utf-8")
        assert f"<title>{m.LANDING_TITLE}</title>" in home and "Home - govbot" not in home
        assert '<link rel="canonical" href="https://getgovbot.org/">' in home
        assert '<meta property="og:description" content="A &amp; B">' in home
        assert "ld+json" not in home, "only the About page carries FAQ markup"
        about = (book / "about/index.html").read_text(encoding="utf-8")
        assert '<link rel="canonical" href="https://getgovbot.org/about/">' in about
        ld = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', about, re.S).group(1))
        got = [(q["name"], q["acceptedAnswer"]["text"]) for q in ld["mainEntity"]]
        assert got == [("What is Govbot?", "An open toolkit & dataset."), ("Is it free?", "Yes, see the license ↗. Use govbot.")], got
        dl = (book / "download/index.html").read_text(encoding="utf-8")
        assert 'href="https://getgovbot.org/download/"' in dl and "ld+json" not in dl
        hear = (book / "dashboard/hearings.html").read_text(encoding="utf-8")
        assert hear.count("canonical") == 1 and hear.count("og:title") == 1 and "example.test/own" in hear
        for name in ("illinois-elections.html", "illinois-elections-v1.html"):
            assert "govbot/dashboard" not in (book / "dashboard" / name).read_text(encoding="utf-8")
        # One shared preview image on every page, redirect pages included; a page's own image or card is replaced.
        tags = ['property="og:image" content="https://getgovbot.org/og.png"', 'property="og:image:width" content="1200"',
                'property="og:image:height" content="630"', 'property="og:image:alt"', 'name="twitter:card" content="summary_large_image"',
                'name="twitter:image" content="https://getgovbot.org/og.png"', 'name="twitter:image:alt"']
        for p in book.rglob("*.html"):
            text = p.read_text(encoding="utf-8")
            if p.name in ("print.html", "toc.html"):
                assert "og:image" not in text
                continue
            for tag in tags:
                assert text.count(tag) == 1, (p.name, tag)
            assert text.count("og:image\"") == 1 and text.count("twitter:image\"") == 1 and text.count("twitter:card") == 1, p.name
            assert "example.test/own.png" not in text and 'content="summary"' not in text, p.name
        assert "example.test/own" in hear, "the page's own canonical is kept"
        before = {p.name: p.read_text(encoding="utf-8") for p in book.rglob("*.html")}
        assert m.main(["--book", str(book), "--root", str(root)]) == 0
        assert before == {p.name: p.read_text(encoding="utf-8") for p in book.rglob("*.html")}, "running twice must change nothing"
    assert m.page_url(Path("a/b/index.html")) == "https://getgovbot.org/a/b/"
    assert m.sitemap_xml(["https://x/?a=1&b=2"]).count("&amp;") == 1
    print("ok")


def test_build_sitemap():
    run()


def test_og_image_is_the_size_the_tags_say():
    import build_og_image as og
    assert og.check() == 0, "docs/src/og.png must be a 1200x630 PNG under 300 KB (python3 scripts/build_og_image.py)"


if __name__ == "__main__":
    run()
