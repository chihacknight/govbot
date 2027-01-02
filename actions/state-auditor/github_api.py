"""The few GitHub REST calls the auditor makes, with nothing but the standard library.

Every call that fails raises ApiError with the status and GitHub's message, so the caller can name
the input it couldn't read. The token is the auditor repo's own GITHUB_TOKEN: tested 2026-12-06, it
reads the public scraper and data repos in other orgs, artifact downloads included, even with
`permissions: {}` (artifact downloads are refused without any token).
"""
import http.client
import io
import json
import urllib.error
import urllib.request
import zipfile

API = "https://api.github.com"


class ApiError(Exception):
    def __init__(self, status, message):
        super().__init__(f"HTTP {status}: {message}")
        self.status = status


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


class GitHub:
    def __init__(self, token, timeout=60):
        self.token = token
        self.timeout = timeout
        self.calls = 0

    def _open(self, url, accept="application/vnd.github+json", method="GET", body=None, follow=True, max_bytes=None):
        headers = {"Accept": accept, "X-GitHub-Api-Version": "2022-11-28", "User-Agent": "govbot-state-auditor"}
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        data = None
        if body is not None:
            data = json.dumps(body).encode()
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        opener = urllib.request.build_opener() if follow else urllib.request.build_opener(_NoRedirect)
        self.calls += 1
        try:
            with opener.open(req, timeout=self.timeout) as r:
                if max_bytes is None:
                    return r.status, dict(r.headers), r.read()
                # A file over max_bytes is refused before it's read (Content-Length) or once the limit is passed
                length = r.headers.get("Content-Length")
                if length and length.isdigit() and int(length) > max_bytes:
                    raise ValueError(f"{int(length):,} bytes (over {max_bytes:,}): not read")
                data = r.read(max_bytes + 1)
                if len(data) > max_bytes:
                    raise ValueError(f"over {max_bytes:,} bytes: not read")
                return r.status, dict(r.headers), data
        except urllib.error.HTTPError as e:
            if not follow and e.code in (301, 302, 303, 307, 308):
                return e.code, dict(e.headers), b""
            try:
                message = json.loads(e.read()).get("message", e.reason)
            except Exception:
                message = e.reason
            raise ApiError(e.code, message) from None
        except (urllib.error.URLError, TimeoutError, OSError, http.client.HTTPException) as e:
            # a reset or cut connection, also mid-read: a failed read like any other, never a crash
            raise ApiError(0, str(getattr(e, "reason", e)) or type(e).__name__) from None

    def get(self, path):
        return json.loads(self._open(f"{API}/{path}")[2])

    def get_pages(self, path, key, max_pages=5):
        """A list endpoint, page by page (100 a page)."""
        out = []
        sep = "&" if "?" in path else "?"
        for page in range(1, max_pages + 1):
            items = self.get(f"{path}{sep}per_page=100&page={page}")[key]
            out += items
            if len(items) < 100:
                break
        return out

    def raw(self, repo, path, ref=None, max_bytes=None):
        """A file's bytes as text, through the contents API's raw media type (files up to 100 MB; the JSON form stops
        at 1 MB). With max_bytes, a longer file is a ValueError, refused before or while it's read."""
        return self.raw_bytes(repo, path, ref, max_bytes).decode()

    def raw_bytes(self, repo, path, ref=None, max_bytes=None):
        """raw, as the file's bytes (not decoded)."""
        q = f"?ref={ref}" if ref else ""
        return self._open(f"{API}/repos/{repo}/contents/{path}{q}", accept="application/vnd.github.raw",
                          max_bytes=max_bytes)[2]

    def artifact_file(self, repo, artifact_id, name):
        """One file out of an artifact's zip. The API answers with a redirect to blob storage, which
        must be fetched without our Authorization header."""
        status, headers, body = self._open_moved(f"{API}/repos/{repo}/actions/artifacts/{artifact_id}/zip")
        if status in (301, 302, 303, 307, 308):
            body = self._download(headers, "artifact download")
        try:
            return zipfile.ZipFile(io.BytesIO(body)).read(name)
        except (zipfile.BadZipFile, zipfile.LargeZipFile, EOFError, KeyError, OSError) as e:
            # a cut download or an artifact without the file: a failed read, never a crash (review #464, second 7)
            raise ApiError(0, f"artifact zip unreadable: {e or type(e).__name__}") from None

    def _open_moved(self, url):
        """Like _open without following redirects, except a redirect within GitHub's API, which is followed
        with our token: a renamed repo's old name answers 301 to api.github.com/repositories/<id>/... first
        (12-12: vi-legislation → vi-36-scraper; followed without the token, the download was a 401). Only
        the redirect to blob storage is left to _download."""
        status, headers, body = self._open(url, follow=False)
        for _ in range(3):
            location = headers.get("Location") or headers.get("location") or ""
            if status not in (301, 302, 303, 307, 308) or not location.startswith(API + "/"):
                break
            status, headers, body = self._open(location, follow=False)
        return status, headers, body

    def _download(self, headers, what):
        """Follow one redirect to blob storage, without our Authorization header. Every failure, a cut
        connection included, is an ApiError."""
        location = headers.get("Location") or headers.get("location")
        if not location:
            raise ApiError(0, f"{what}: redirect without a location")
        self.calls += 1
        try:
            with urllib.request.urlopen(location, timeout=self.timeout) as r:
                return r.read()
        except urllib.error.HTTPError as e:
            raise ApiError(e.code, what) from None
        except (urllib.error.URLError, TimeoutError, OSError, http.client.HTTPException) as e:
            raise ApiError(0, f"{what}: {getattr(e, 'reason', e) or type(e).__name__}") from None

    def job_log(self, repo, job_id):
        """A job's plain-text log. Like artifacts, the API answers with a redirect to blob storage,
        fetched without our Authorization header."""
        status, headers, body = self._open_moved(f"{API}/repos/{repo}/actions/jobs/{job_id}/logs")
        if status in (301, 302, 303, 307, 308):
            body = self._download(headers, "job log download")
        return body.decode("utf-8", "replace")

    def post(self, path, body):
        return json.loads(self._open(f"{API}/{path}", method="POST", body=body)[2])
