#!/usr/bin/env python3
"""Offline tests: an original over 95 MiB isn't kept in refs/govbot/files (GitHub refuses files of 100 MiB or
more, and one would block every save). Its copy goes on the data repo's govbot-originals-too-big release (GitHub's
API faked here), it goes on the repo's list, and a PDF's text is still kept; a version is held only once its copy
is; the files view refuses any new file over the limit whatever wrote it. Everything at or under the limit is
kept as before. See utils/too_big.py.

The files are made up: zeros in memory, or sparse files on disk, so the tests stay fast.

    cd actions/extract && python3 -m unittest test_too_big
"""
import hashlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

HERE = Path(__file__).parent
sys.path.insert(0, str(HERE))
os.environ.pop("EXTRACT_MAX_ORIGINAL_BYTES", None)  # the real limit
from utils import files_branch as fb  # noqa: E402
from utils import text_extraction as te  # noqa: E402
from utils import too_big  # noqa: E402
from utils.two_branch import TwoBranch  # noqa: E402

BILL = "country:us/state:ma/sessions/194th/bills/HD1"
PDF_URL = "https://malegislature.gov/Bills/194/HD1.pdf"
XML_URL = "https://example.org/HD1.xml"
REPO = "govbot-data/ma-194th"
API = "https://api.example.test"


SCHEMA = HERE.parent.parent / "schemas" / "govbot.originals_too_big.schema.json"


def valid(test, lines):
    """Every line of the list matches schemas/govbot.originals_too_big.schema.json (when jsonschema is here)."""
    try:
        import jsonschema
    except ImportError:
        return
    schema = json.loads(SCHEMA.read_text())
    for e in lines:
        test.assertEqual([x.message for x in jsonschema.Draft7Validator(schema).iter_errors(e)], [], e)


class Response:
    def __init__(self, status, body=None):
        self.status_code, self.body = status, body
        self.text = json.dumps(body) if body is not None else ""

    def json(self):
        return self.body


class FakeGitHub:
    """GitHub's releases API as far as too_big.Releases uses it: one repo, its releases and their assets."""

    def __init__(self, release=None, assets=(), fail_upload=False, upload_digest=True):
        self.calls, self.release, self.assets = [], release, list(assets)
        self.fail_upload, self.upload_digest = fail_upload, upload_digest

    def request(self, method, url, headers=None, timeout=None, json=None, data=None):
        self.calls.append((method, url.split("?")[0], json))
        base = f"{API}/repos/{REPO}"
        if method == "GET" and url == f"{base}/releases/tags/{too_big.RELEASE_TAG}":
            return Response(200, self.release) if self.release else Response(404, {"message": "Not Found"})
        if method == "GET" and url == base:
            return Response(200, {"default_branch": "main"})
        if method == "POST" and url == f"{base}/releases":
            self.release = {"id": 7, "draft": json["draft"], "prerelease": json["prerelease"],
                            "upload_url": f"https://uploads.example.test/repos/{REPO}/releases/7/assets{{?name,label}}"}
            return Response(201, self.release)
        if method == "GET" and url.startswith(f"{base}/releases/7/assets"):
            return Response(200, self.assets if "page=1" in url else [])
        if method == "POST" and url.startswith(f"https://uploads.example.test/repos/{REPO}/releases/7/assets?name="):
            if self.fail_upload:
                return Response(502, {"message": "Bad Gateway"})
            name = url.split("name=", 1)[1]
            body = data if isinstance(data, bytes) else data.read()
            a = {"id": 100 + len(self.assets), "name": name, "size": len(body), "state": "uploaded",
                 "browser_download_url": f"https://github.com/{REPO}/releases/download/{too_big.RELEASE_TAG}/{name}",
                 **({"digest": "sha256:" + hashlib.sha256(body).hexdigest()} if self.upload_digest else {})}
            self.assets.append(a)
            return Response(201, a)
        if method == "DELETE":
            self.assets = [a for a in self.assets if not url.endswith(f"/assets/{a['id']}")]
            return Response(204)
        return Response(599, {"message": f"unexpected {method} {url}"})

    def uploads(self):
        return [c for c in self.calls if c[0] == "POST" and c[1].startswith("https://uploads.")]


def keeper(gh):
    return too_big.Releases(REPO, "t0ken", http=gh, api=API)


class Limit(unittest.TestCase):
    def test_the_limit_is_95_mib_under_githubs_100(self):
        self.assertEqual(too_big.LIMIT, 95 * 1024 * 1024)
        self.assertLess(too_big.LIMIT, 100 * 1024 * 1024)

    def test_the_tests_setting_can_lower_the_limit_but_never_raise_it(self):
        for env, want in (("150", 150), (str(200 * 1024 * 1024), 95 * 1024 * 1024)):
            r = subprocess.run([sys.executable, "-c", "from utils import too_big; print(too_big.LIMIT)"], cwd=HERE,
                               capture_output=True, text=True, env={**os.environ, "EXTRACT_MAX_ORIGINAL_BYTES": env})
            self.assertEqual(r.stdout.strip(), str(want), r.stderr)

    def test_asset_names_are_the_sha256_and_a_plain_name(self):
        self.assertEqual(too_big.asset_name("ab" * 32, "HD 1 (Bill Text).pdf"), "abababababababab-HD_1_Bill_Text_.pdf")
        self.assertEqual(too_big.asset_name("cd" * 32, ""), "cdcdcdcdcdcdcdcd-original")


class Release(unittest.TestCase):
    """too_big.Releases against a faked API."""

    def test_the_release_is_made_on_first_use_as_a_prerelease_that_is_never_latest(self):
        gh = FakeGitHub()
        got = keeper(gh).keep("abcd-HD1.pdf", 5, hashlib.sha256(b"hello").hexdigest(), data=b"hello")
        [create] = [c[2] for c in gh.calls if c[0] == "POST" and c[1].endswith("/releases")]
        self.assertEqual({k: create[k] for k in ("tag_name", "target_commitish", "draft", "prerelease", "make_latest")},
                         {"tag_name": "govbot-originals-too-big", "target_commitish": "main", "draft": False,
                          "prerelease": True, "make_latest": "false"})
        self.assertIn("over 95 MiB", create["body"])
        self.assertIn(too_big.LIST, create["body"])
        self.assertIn("jurisdiction", create["body"])
        self.assertNotIn(" state", create["body"])  # public wording: jurisdiction
        self.assertEqual(got, {"kept_at": f"https://github.com/{REPO}/releases/download/govbot-originals-too-big/abcd-HD1.pdf",
                               "by": "sha256", "note": "uploaded"})
        self.assertFalse([c for c in gh.calls if c[0] in ("PATCH", "PUT")])  # the release is never edited

    def test_the_same_bytes_already_there_arent_uploaded_again(self):
        sha = hashlib.sha256(b"hello").hexdigest()
        gh = FakeGitHub(release={"id": 7, "draft": False, "prerelease": True, "upload_url": "https://uploads.example.test/x{?name}"},
                        assets=[{"id": 1, "name": "abcd-HD1.pdf", "size": 5, "state": "uploaded", "digest": f"sha256:{sha}",
                                 "browser_download_url": "https://github.com/x/y/releases/download/t/abcd-HD1.pdf"}])
        got = keeper(gh).keep("abcd-HD1.pdf", 5, sha, data=b"hello")
        self.assertEqual((got["by"], got["note"]), ("sha256", "already on the release"))
        self.assertEqual(gh.uploads(), [])
        self.assertFalse([c for c in gh.calls if c[0] == "POST"])  # no release made either

    def test_an_asset_of_that_name_with_other_bytes_is_never_replaced(self):
        gh = FakeGitHub(release={"id": 7, "draft": False, "prerelease": True, "upload_url": "https://uploads.example.test/x{?name}"},
                        assets=[{"id": 1, "name": "abcd-HD1.pdf", "size": 9, "state": "uploaded", "browser_download_url": "u"}])
        with self.assertRaisesRegex(too_big.KeepFailed, "never replaced"):
            keeper(gh).keep("abcd-HD1.pdf", 5, hashlib.sha256(b"hello").hexdigest(), data=b"hello")
        self.assertEqual((gh.uploads(), [c for c in gh.calls if c[0] == "DELETE"]), ([], []))

    def test_a_release_someone_made_latest_or_draft_is_refused_not_edited(self):
        gh = FakeGitHub(release={"id": 7, "draft": False, "prerelease": False, "upload_url": "https://uploads.example.test/x"})
        with self.assertRaisesRegex(too_big.KeepFailed, "isn't a published prerelease"):
            keeper(gh).keep("abcd-HD1.pdf", 5, "0" * 64, data=b"hello")
        self.assertEqual(gh.uploads(), [])

    def test_an_upload_that_doesnt_match_is_deleted_and_fails(self):
        gh = FakeGitHub()
        with self.assertRaisesRegex(too_big.KeepFailed, "doesn't match"):
            keeper(gh).keep("abcd-HD1.pdf", 5, "0" * 64, data=b"hello")  # the wrong sha256
        self.assertEqual(gh.assets, [])


class Extract(unittest.TestCase):
    """extract_bill_text_from_metadata with the download and GitHub faked."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.ws = Path(self.tmp.name) / "ws"
        self.bill = self.ws / BILL
        self.bill.mkdir(parents=True)
        self.files = Path(self.tmp.name) / "scratch" / BILL / "files"  # extract works in the scratch copy
        self.files.mkdir(parents=True)
        self.gh = FakeGitHub()
        p = mock.patch.object(too_big, "keeper_for", side_effect=lambda ws: (keeper(self.gh), None))
        p.start()
        self.addCleanup(p.stop)
        self.summary = Path(self.tmp.name) / "summary.md"
        e = mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(self.summary)})
        e.start()
        self.addCleanup(e.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def metadata(self, url, media_type):
        md = self.bill / "metadata.json"
        md.write_text(json.dumps({"identifier": "HD1", "versions": [
            {"note": "Bill Text", "links": [{"url": url, "media_type": media_type}]}]}))
        return md

    def pdf(self, body, text="AN ACT making appropriations, in many words. " * 20):
        return mock.patch.object(te, "extract_pdf", return_value={"raw_bytes": body, "text": text, "tool": "PyMuPDF",
                                                                  "has_visual_markup": False,
                                                                  "large": {"pages": 2000, "bytes": len(body)}})

    def listed(self):
        f = self.ws / too_big.LIST
        got = [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []
        valid(self, got)
        return got

    def errors(self):
        f = self.ws / too_big.ERRORS
        return json.loads(f.read_text()) if f.exists() else {}

    def run_once(self, md, body):
        out = io.StringIO()
        with self.pdf(body), redirect_stdout(out):
            got = te.extract_bill_text_from_metadata(md, self.files)
        return got, out.getvalue()

    def test_a_pdf_over_the_limit_keeps_its_text_here_and_its_original_on_the_release(self):
        body = bytes(too_big.LIMIT + 1)
        sha = hashlib.sha256(body).hexdigest()
        md = self.metadata(PDF_URL, "application/pdf")
        self.assertEqual(self.run_once(md, body)[0], (True, None))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        self.assertFalse((self.files / name).exists())  # not in refs/govbot/files
        self.assertEqual(len(self.gh.uploads()), 1)
        self.assertEqual(self.gh.assets[0]["name"], f"{sha[:16]}-{name}")
        text = (self.files / name.replace(".pdf", "_extracted.txt")).read_text()
        self.assertIn(f"Original Not Kept: {too_big.LIMIT + 1} bytes, sha256 {sha}", text)
        self.assertIn(f"kept as a download on this repo's releases page: https://github.com/{REPO}/releases/download/"
                      f"govbot-originals-too-big/{sha[:16]}-{name}", text)
        self.assertIn("AN ACT making appropriations", text)
        [e] = self.listed()
        self.assertEqual({k: e[k] for k in ("bill", "version", "url", "media_type", "bytes", "sha256", "limit_bytes",
                                            "text_kept", "found_by", "path", "asset", "kept_sha256_verified")},
                         {"bill": BILL, "version": "Bill Text", "url": PDF_URL, "media_type": "application/pdf",
                          "bytes": too_big.LIMIT + 1, "sha256": sha, "limit_bytes": too_big.LIMIT, "text_kept": True,
                          "found_by": "extract", "path": f"{BILL}/files/{name}", "asset": f"{sha[:16]}-{name}",
                          "kept_sha256_verified": True})
        self.assertTrue(e["kept_at"].endswith(f"/{sha[:16]}-{name}"))
        self.assertRegex(e["seen_at"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")
        self.assertEqual(self.errors(), {})
        # the next run has it: nothing downloaded, nothing uploaded or listed again, and the bill isn't held up
        with mock.patch.object(te, "extract_pdf", side_effect=AssertionError("downloaded again")), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (True, None))
        self.assertEqual(te.versions_not_held(md, self.files), [])
        self.assertEqual(too_big.not_kept(self.bill), [])
        self.assertEqual((len(self.listed()), len(self.gh.uploads())), (1, 1))

    def test_a_failed_upload_leaves_the_version_unheld_says_so_and_is_tried_again_until_kept(self):
        body = bytes(too_big.LIMIT + 1)
        md = self.metadata(PDF_URL, "application/pdf")
        self.gh.fail_upload = True
        for night in (1, 2, 3):
            got, out = self.run_once(md, body)
            self.assertEqual(got, (True, None))  # the text is kept
            self.assertIn("::error::An original too big for git has no copy kept", out)
            [err] = self.errors().values()
            self.assertEqual(err["tries"], night)
            self.assertIn("HTTP 502", err["last_error"])
            self.assertEqual(("a person needs to look" in out), night >= too_big.ALARM_AFTER)
            # not held: the rebuild says it's missing, and the skip check sends the bill down the full path
            self.assertEqual(te.versions_not_held(md, self.files), ["Bill Text"])
            with redirect_stdout(io.StringIO()):
                self.assertFalse(te.should_skip_bill_for_text_extraction(md, two_branch=True))
        [e] = self.listed()  # listed once, with no copy
        self.assertEqual((e["kept_at"], e["kept_sha256_verified"]), (None, False))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        self.assertIn("no copy kept yet", (self.files / name.replace(".pdf", "_extracted.txt")).read_text())
        self.assertIn("no copy kept (try 3)", self.summary.read_text())
        self.assertIn("a person needs to look", self.summary.read_text())
        # the fourth night GitHub works: a second line says it's kept, the error is gone, the version held
        self.gh.fail_upload = False
        self.run_once(md, body)
        self.assertEqual([x["kept_sha256_verified"] for x in self.listed()], [False, True])
        self.assertFalse((self.ws / too_big.ERRORS).exists())
        self.assertEqual(te.versions_not_held(md, self.files), [])
        self.assertEqual(too_big.not_kept(self.bill), [])

    def test_no_token_is_not_configured_said_but_not_counted_as_a_try(self):
        md = self.metadata(PDF_URL, "application/pdf")
        with mock.patch.object(too_big, "keeper_for", return_value=(None, "no token (GOVBOT_RELEASE_TOKEN isn't set)")):
            for _ in range(4):
                _, out = self.run_once(md, bytes(too_big.LIMIT + 1))
        self.assertIn("Keeping copies isn't configured here (no token (GOVBOT_RELEASE_TOKEN isn't set))", out)
        self.assertNotIn("a person needs to look", out)
        [err] = self.errors().values()
        self.assertEqual((err["tries"], err["not_configured"]), (0, True))
        self.assertIn("no copy kept (not configured)", self.summary.read_text())
        self.assertEqual(too_big.not_kept(self.bill), [PDF_URL])  # still not held: tried again where it can be

    def test_a_copy_github_gives_no_digest_for_is_checked_by_size_and_says_so(self):
        self.gh.upload_digest = False
        md = self.metadata(PDF_URL, "application/pdf")
        self.run_once(md, bytes(too_big.LIMIT + 1))
        [e] = self.listed()
        self.assertEqual((e["kept_sha256_verified"], e["kept_verified_by"]), (False, "size"))
        self.assertEqual(te.versions_not_held(md, self.files), [])

    def test_a_bad_line_in_the_list_is_skipped_loudly_and_breaks_nothing(self):
        md = self.metadata(PDF_URL, "application/pdf")
        self.run_once(md, bytes(too_big.LIMIT + 1))
        good = (self.ws / too_big.LIST).read_text()
        (self.ws / too_big.LIST).write_text("<<<<<<< HEAD\n" + good + '{"bill": "cut of')  # a marker and a cut line
        out = io.StringIO()
        with redirect_stdout(out):
            self.assertEqual(te.versions_not_held(md, self.files), [])  # the good line still counts
            self.assertFalse(te.should_skip_bill_for_text_extraction(md, two_branch=True) is None)
        self.assertIn(f"::error::{too_big.LIST} line 1 isn't a JSON object", out.getvalue())
        self.assertIn(f"::error::{too_big.LIST} line 3 isn't a JSON object", out.getvalue())
        # a new line goes on its own line, after the cut one
        with redirect_stdout(io.StringIO()):
            too_big.record(self.bill, url=XML_URL, version="v", media_type="text/xml", size=too_big.LIMIT + 1,
                           sha256="9" * 64, text_kept=False, data=b"x" * 10)
        lines = (self.ws / too_big.LIST).read_text().splitlines()
        self.assertEqual((lines[2], json.loads(lines[3])["url"]), ('{"bill": "cut of', XML_URL))

    def test_a_pdf_at_the_limit_is_kept_as_before(self):
        body = bytes(too_big.LIMIT)
        md = self.metadata(PDF_URL, "application/pdf")
        self.assertEqual(self.run_once(md, body)[0], (True, None))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        self.assertEqual((self.files / name).stat().st_size, too_big.LIMIT)
        self.assertNotIn("Original Not Kept", (self.files / name.replace(".pdf", "_extracted.txt")).read_text())
        self.assertEqual((self.listed(), self.gh.calls), ([], []))

    def test_a_text_without_its_original_and_not_listed_isnt_held(self):
        md = self.metadata(PDF_URL, "application/pdf")
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        (self.files / name.replace(".pdf", "_extracted.txt")).write_text("text\n")
        self.assertEqual(te.versions_not_held(md, self.files), ["Bill Text"])

    def test_a_pdf_over_the_limit_with_no_text_is_too_big_and_no_text_layer(self):
        md = self.metadata(PDF_URL, "application/pdf")
        with self.pdf(bytes(too_big.LIMIT + 1), text=None), redirect_stdout(io.StringIO()):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "no_text_layer+too_big"))
        self.assertEqual(list(self.files.iterdir()), [])
        self.assertEqual([(e["text_kept"], e["kept_sha256_verified"]) for e in self.listed()], [(False, True)])

    def test_a_document_over_the_ceiling_isnt_downloaded_and_is_too_big(self):
        md = self.metadata(XML_URL, "text/xml")
        te.reset_error_tracking()
        with mock.patch.object(te, "download_bill_text", return_value=None), \
                mock.patch.object(te, "get_last_download_too_big", return_value=3 * 1024 ** 3), \
                redirect_stdout(io.StringIO()) as out:
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "too_big"))
        self.assertIn(f"::error::HD1: {XML_URL} is over {too_big.MAX_DOWNLOAD} bytes", out.getvalue())
        self.assertEqual([r["url"] for r in te.get_failed_bills_summary()["too_big"]], [XML_URL])  # in the run's lists

    def test_a_pdf_kept_with_no_text_is_held_and_not_downloaded_again(self):
        md = self.metadata(PDF_URL, "application/pdf")
        with self.pdf(bytes(too_big.LIMIT + 1), text=None), redirect_stdout(io.StringIO()):
            te.extract_bill_text_from_metadata(md, self.files)
        self.assertEqual(te.versions_not_held(md, self.files), [])
        with mock.patch.object(te, "extract_pdf", side_effect=AssertionError("downloaded again")), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "no_text_layer+too_big"))
        self.assertEqual(len(self.listed()), 1)

    def test_a_kept_copy_of_other_bytes_than_the_text_was_read_from_isnt_held(self):
        md = self.metadata(PDF_URL, "application/pdf")
        self.run_once(md, bytes(too_big.LIMIT + 1))
        name = te.create_safe_filename(PDF_URL, "Bill Text", "pdf")
        text = self.files / name.replace(".pdf", "_extracted.txt")
        self.assertEqual(te.versions_not_held(md, self.files), [])
        text.write_text(text.read_text().replace(self.listed()[0]["sha256"], "0" * 64))  # read from other bytes
        self.assertEqual(te.versions_not_held(md, self.files), ["Bill Text"])
        text.unlink()  # or no text at all, when one was read
        self.assertEqual(te.versions_not_held(md, self.files), ["Bill Text"])

    def test_a_page_whose_bytes_change_adds_no_line_while_no_copy_is_kept(self):
        md = self.metadata(PDF_URL, "application/pdf")
        self.gh.fail_upload = True
        for night in range(4):  # other bytes every night
            self.run_once(md, bytes(too_big.LIMIT) + bytes([night + 1]))
        [e] = self.listed()
        [err] = self.errors().values()
        self.assertEqual(err["tries"], 4)  # counted as one file, so the alarm still comes
        self.gh.fail_upload = False
        self.run_once(md, bytes(too_big.LIMIT) + b"\x09")
        self.assertEqual([x["kept_sha256_verified"] for x in self.listed()], [False, True])
        self.assertEqual(self.errors(), {})

    def test_an_xml_page_over_the_limit_isnt_parsed_its_copy_is_kept_once(self):
        md = self.metadata(XML_URL, "text/xml")
        body = b"<?xml version='1.0'?>" + bytes(too_big.LIMIT)
        with mock.patch.object(te, "download_bill_text", return_value=body) as download, \
                mock.patch.object(te, "extract_text_from_xml", side_effect=AssertionError("parsed")), \
                redirect_stdout(io.StringIO()):
            for _ in range(3):  # its copy kept, there's no text to gain: downloaded, uploaded and listed once
                self.assertEqual(te.extract_bill_text_from_metadata(md, self.files), (False, "too_big"))
        self.assertEqual(download.call_count, 1)
        self.assertEqual(te.versions_not_held(md, self.files), [])  # a rebuild doesn't send it down again
        self.assertEqual(list(self.files.iterdir()), [])
        [e] = self.listed()
        self.assertEqual((e["url"], e["bytes"], e["text_kept"], e["kept_sha256_verified"]), (XML_URL, len(body), False, True))
        self.assertEqual(len(self.gh.uploads()), 1)


class Origin(unittest.TestCase):
    """keeper_for's reason is written in a committed file: never with the origin's credentials (review S3)."""

    def test_an_origin_url_is_never_written_with_its_credentials(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp) / "ws"
            bill = ws / BILL
            bill.mkdir(parents=True)
            subprocess.run(["git", "init", "-q", str(ws)], check=True)
            for origin, shown in (("https://user:t0ken@mirror.example/x?key=1", "https://mirror.example/x"),
                                  ("git@gitlab.example:o/r.git", "gitlab.example:o/r.git")):
                subprocess.run(["git", "-C", str(ws), "remote", "remove", "origin"], capture_output=True)
                subprocess.run(["git", "-C", str(ws), "remote", "add", "origin", origin], check=True)
                too_big._KEEPERS.clear()
                with mock.patch.dict(os.environ, {"GOVBOT_RELEASE_TOKEN": "t"}):
                    self.assertEqual(too_big.keeper_for(ws), (None, f"origin isn't a github.com repo ({shown})"))
            subprocess.run(["git", "-C", str(ws), "remote", "set-url", "origin", "https://user:t0ken@mirror.example/x"], check=True)
            too_big._KEEPERS.clear()
            out = io.StringIO()
            with mock.patch.dict(os.environ, {"GOVBOT_RELEASE_TOKEN": "t"}), redirect_stdout(out):
                too_big.record(bill, url=XML_URL, version="v", media_type="text/xml", size=10, sha256="9" * 64,
                               text_kept=False, data=b"x" * 10)
            too_big._KEEPERS.clear()
            written = out.getvalue() + (ws / too_big.ERRORS).read_text() + (ws / too_big.LIST).read_text()
            self.assertIn("mirror.example", written)
            self.assertNotIn("t0ken", written)


class Streamed:
    """A streamed requests.Response, as far as common.read_body uses it."""

    def __init__(self, body=b"", length=None, chunk=64):
        self.body, self.chunk, self.read, self.closed = body, chunk, 0, False
        self.headers = {"Content-Length": str(len(body) if length is None else length)}
        self._content, self._content_consumed = False, False

    def iter_content(self, n):
        for i in range(0, len(self.body), self.chunk):
            self.read += self.chunk
            yield self.body[i:i + self.chunk]

    def close(self):
        self.closed = True


class ReadBody(unittest.TestCase):
    """common.read_body: every download read with a hard ceiling, and none over the limit held in memory whole."""

    def setUp(self):
        from utils import common
        self.common = common
        self.addCleanup(common.forget_last_download)

    def test_a_body_up_to_the_limit_is_bytes_as_before(self):
        r = Streamed(b"x" * 1000)
        self.assertEqual(self.common.read_body(r, limit=1000, ceiling=5000), b"x" * 1000)
        self.assertIs(type(r._content), bytes)

    def test_a_bigger_one_is_read_from_a_temporary_file(self):
        body = bytes(range(256)) * 20
        got = self.common.read_body(Streamed(body), limit=1000, ceiling=10000)
        self.assertIsInstance(got, memoryview)  # mapped from the file, not held in memory
        self.assertEqual((len(got), bytes(got[:5]), hashlib.sha256(got).hexdigest()),
                         (len(body), body[:5], hashlib.sha256(body).hexdigest()))
        gh = FakeGitHub()  # and it uploads from there
        keeper(gh).keep("a", len(body), hashlib.sha256(body).hexdigest(), data=got)
        self.assertEqual(gh.assets[0]["digest"], "sha256:" + hashlib.sha256(body).hexdigest())

    def test_a_content_length_over_the_ceiling_isnt_read_at_all(self):
        r = Streamed(b"x" * 10, length=3 * 1024 ** 3)
        with self.assertRaises(self.common.TooLarge):
            self.common.read_body(r)
        self.assertEqual((r.read, r.closed, self.common.get_last_download_too_big()), (0, True, 3 * 1024 ** 3))

    def test_a_body_that_passes_the_ceiling_as_it_comes_is_stopped_there(self):
        r = Streamed(b"x" * 10000, length=0)  # a server that says nothing useful
        with self.assertRaises(self.common.TooLarge):
            self.common.read_body(r, limit=1000, ceiling=5000)
        self.assertTrue(r.closed)
        self.assertLessEqual(r.read, 5000 + 64)

    def test_congress_govs_fallbacks_dont_read_a_body_over_the_ceiling_again(self):
        # review D3: download_with_retry stopped at the ceiling (no Content-Length); no other read is tried
        def stopped(*a, **kw):
            self.common._last_download_too_big = 3 * 1024 ** 3
            return None
        other = mock.Mock(get=mock.Mock(side_effect=AssertionError("read again")))
        for url in ("https://www.congress.gov/bill/119th-congress/house-bill/1/text",
                    "https://www.congress.gov/amendment/119th-congress/house-amendment/1"):
            with mock.patch.object(te, "download_with_retry", side_effect=stopped) as dl, \
                    mock.patch.object(te, "fetch_working_proxies"), mock.patch.object(te, "rotate_session", return_value=other), \
                    redirect_stdout(io.StringIO()):
                self.assertIsNone(te.download_congress_gov_content(url))
            self.assertEqual(dl.call_count, 1)
        other.get.assert_not_called()

    def test_download_with_retry_gives_up_at_once_and_says_why(self):
        r = Streamed(b"x", length=3 * 1024 ** 3)
        r.status_code = 200
        r.raise_for_status = lambda: None
        with mock.patch.object(self.common.session, "get", return_value=r) as get, \
                mock.patch.object(self.common.time, "sleep"), redirect_stdout(io.StringIO()):
            self.assertIsNone(self.common.download_with_retry("https://example.org/huge.pdf"))
        self.assertEqual(get.call_count, 1)  # not retried
        self.assertTrue(get.call_args.kwargs["stream"])
        self.assertIn("too big", self.common.get_last_download_error())


def sparse(path: Path, size: int):
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "wb") as f:
        f.truncate(size)


class FilesGuard(unittest.TestCase):
    """FilesView.record: nothing over the limit enters refs/govbot/files, whatever wrote it."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        root = Path(self.tmp.name)
        subprocess.run(["git", "init", "-q", "--bare", str(root / "view.git")], check=True)
        self.view = fb.FilesView(root / "view.git")
        self.view.held = set()
        self.ws, self.scratch = root / "ws", root / "scratch"
        self.folder = self.scratch / BILL / "files"
        (self.ws / BILL).mkdir(parents=True)
        (self.ws / BILL / "metadata.json").write_text("{}")

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_new_file_over_the_limit_is_left_out_loudly_and_the_rest_recorded(self):
        sparse(self.folder / "huge.pdf", too_big.LIMIT + 1)
        (self.folder / "huge_extracted.txt").write_text("words\n")
        seen = []
        err = io.StringIO()
        with redirect_stderr(err):
            got = self.view.record(BILL, self.folder, on_too_big=lambda *a: seen.append(a))
        self.assertEqual(got, [f"{BILL}/files/huge_extracted.txt"])
        self.assertEqual(list(self.view.pending), [f"{BILL}/files/huge_extracted.txt"])
        self.assertEqual([(p, n) for p, _, n in seen], [(f"{BILL}/files/huge.pdf", too_big.LIMIT + 1)])
        self.assertIn(f"::error::{BILL}/files/huge.pdf is {too_big.LIMIT + 1} bytes", err.getvalue())

    def test_one_already_on_files_unchanged_stays_and_says_nothing(self):
        sparse(self.folder / "big.pdf", too_big.LIMIT + 1)
        oid = subprocess.run(["git", "hash-object", str(self.folder / "big.pdf")], capture_output=True,
                             text=True).stdout.strip()
        self.view.entries[f"{BILL}/files/big.pdf"] = ("100644", oid)
        err = io.StringIO()
        with redirect_stderr(err):
            self.assertEqual(self.view.record(BILL, self.folder, on_too_big=lambda *a: self.fail(a)), [])
        self.assertEqual(err.getvalue(), "")

    def test_extract_keeps_and_lists_what_the_guard_left_out(self):
        sparse(self.folder / "huge.pdf", too_big.LIMIT + 1)
        gh = FakeGitHub()
        tb = TwoBranch(self.ws, self.view, self.scratch, build_every=1000, checkpoint_seconds=10 ** 9)
        with mock.patch.object(too_big, "keeper_for", return_value=(keeper(gh), None)), \
                redirect_stderr(io.StringIO()), redirect_stdout(io.StringIO()):
            tb.done(self.ws / BILL / "metadata.json")
        [e] = [json.loads(x) for x in (self.ws / too_big.LIST).read_text().splitlines()]
        sha = hashlib.sha256(bytes(too_big.LIMIT + 1)).hexdigest()  # a sparse file is zeros
        self.assertEqual({k: e[k] for k in ("bill", "url", "path", "bytes", "found_by", "text_kept", "sha256",
                                            "asset", "kept_sha256_verified")},
                         {"bill": BILL, "url": None, "path": f"{BILL}/files/huge.pdf", "bytes": too_big.LIMIT + 1,
                          "found_by": "files guard", "text_kept": False, "sha256": sha, "asset": f"{sha[:16]}-huge.pdf",
                          "kept_sha256_verified": True})
        self.assertEqual(gh.assets[0]["size"], too_big.LIMIT + 1)  # uploaded from the file on disk
        self.assertEqual(self.view.pending, {})
        self.assertEqual(too_big.not_kept(self.ws / BILL), [])  # no link: never a reason to extract again


if __name__ == "__main__":
    unittest.main()
