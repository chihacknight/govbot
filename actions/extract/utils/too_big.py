"""Originals too big for refs/govbot/files: a stopgap copy on the data repo's releases page, and the repo's list.

GitHub refuses a push with any file of 100 MiB (104,857,600 bytes) or more, and warns over 50 MiB. One such file
in refs/govbot/files would make every save's push of it fail, and main waits for it (scripts/save.sh exits 3), so
the repo would stop updating until someone stepped in. So an original is kept in refs/govbot/files only up to
LIMIT, 95 MiB, the limit govbot sets to stay under GitHub's. Everything at or under it is kept as before, byte for
byte (MA's and PR's originals of 50 to 83 MiB already there stay, and nothing is deleted).

A download is read up to MAX_DOWNLOAD (2 GiB, the most a release asset can be; common.read_body): one over it, by
its Content-Length or as it comes, is stopped, and its version's reason is too_big. A body up to LIMIT is held in
memory as before; a bigger one is written to a temporary file as it comes and read from there (a memoryview of
the file, mapped), so no body over LIMIT is ever held in memory whole.

Above LIMIT, extract (text_extraction.py) doesn't write the original into refs/govbot/files, and:
- it uploads the bytes as an asset of one release on the data repo itself, RELEASE_TAG, the stopgap until a
  separate store is chosen (that choice is Tamara's, later). The release is made on first use, a prerelease with
  make_latest false, so it is never the repo's "latest"; it is never edited after. An asset is named by the
  file's sha256 (asset_name): the same bytes are the same asset, found and not uploaded again; an asset of that
  name with other bytes is never replaced. The upload happens when the file is seen, before the flush and the
  save, so main's list never names an asset the server lacks.
- the file is added to LIST, .windycivi/originals_too_big.jsonl on main (schemas/govbot.originals_too_big.schema.json):
  bill, version, link, path, media type, size, sha256, when seen, the asset's name, and kept_at (the asset's
  download link) with kept_verified_by ("sha256": GitHub's digest of the uploaded asset matches; "size": GitHub
  gave no digest, and the size matches) and kept_sha256_verified (true only for "sha256"). The list is only ever added to: one line per file (bill, link, sha256, path), one more if a later run
  keeps a copy an earlier one couldn't, and never a second line with no copy for the same link or path. It is
  committed with the rest of .windycivi/ at every save; a save that meets the server's list takes both sides'
  lines (save.sh, format's commit_and_push.sh; merge_list.jq).
- a version is held once its copy is kept and checked (is_kept): with its text, when the text was read from it
  (the text's HEADER line names the same sha256), or alone when there is no text to read (an HTML or XML page
  this big, a PDF with no text layer). So a kept version isn't downloaded again; after #730 a version with no
  text is tried again on #730's 15-day retry only.
- one with no copy kept is not held: a failed upload is an ::error:: and a line in the step summary, and the file
  is in ERRORS (.windycivi/errors/originals_not_kept.json, with how many runs have tried); the bill is taken down
  the full path again every run (should_skip_bill_for_text_extraction), and the version downloaded again, until
  its copy is kept. From ALARM_AFTER tries the ::error:: says a person is needed.
- a PDF's text is still read and kept (pdf_extractor gives any PDF over its 20 MB full-read limit the light read,
  page by page); its _extracted.txt says where the original is (HEADER). An HTML or XML page over LIMIT isn't
  parsed (a parser's tree of a 95 MiB page can take gigabytes), and the version's reason is too_big.
- the substance builder reads LIST: the version's line gets a too_big caveat with the limit and its size, and
  points at the kept copy when there is one.

FilesView.record (files_branch.py) is where extract's files enter refs/govbot/files, and the pipeline manager's
seed too (jurisdictions.py). It refuses a new or changed file over LIMIT whatever wrote it: it isn't recorded,
the log has an ::error:: naming it, and the caller keeps a copy and lists it the same way: extract (found_by
"files guard") moves the file out of the scratch folder into SPOOL, so the builder never points at it, and finds
its link in the bill's metadata; the seed (found_by "seed") lists it before the builder runs. So no push through
FilesView can carry a file GitHub refuses, and main is never held up by one. The ref's other writers don't go
through it: lean.py (originals already on main, so under GitHub's 100 MiB) and commit.py's --files-onto (the
archive fetch's documents, capped at 20 MB).
"""
import datetime
import hashlib
import io
import json
import os
import re
import subprocess
from pathlib import Path
from typing import Optional

# 95 MiB. EXTRACT_MAX_ORIGINAL_BYTES is for tests: a smaller limit, so no test needs a 95 MiB download. It can only
# lower the limit, never raise it.
LIMIT = min(int(os.environ.get("EXTRACT_MAX_ORIGINAL_BYTES") or 95 * 1024 * 1024), 95 * 1024 * 1024)
MAX_DOWNLOAD = 2 * 1024 * 1024 * 1024  # the most a release asset can be: a download over it is stopped
LIST = ".windycivi/originals_too_big.jsonl"
ERRORS = ".windycivi/errors/originals_not_kept.json"
SPOOL = "govbot/originals-too-big"  # in the checkout's git folder, never committed: files the guard took out
HEADER = "Original Not Kept"  # the _extracted.txt header line of a text whose original is over LIMIT
RELEASE_TAG = "govbot-originals-too-big"
ALARM_AFTER = 3  # tries of one file's upload: from then on, the ::error:: says a person is needed
RELEASE_BODY = (
    "Originals too big for git: files a jurisdiction published that are over 95 MiB, which govbot's git storage "
    "(refs/govbot/files) can't hold. Each is kept here byte for byte, as the jurisdiction sent it, named by the "
    "first 16 characters of its sha256 and its file name. Which bill and version each one is, with its link, size "
    f"and sha256: {LIST} on main. This is a stopgap until a lasting store for files this big is chosen. It is not "
    "a data release: the data is the repo itself.")


def mib(n: int) -> str:
    return f"{n / 1024 / 1024:.1f} MiB"


def header_line(size: int, sha256: str, kept_at: Optional[str]) -> str:
    where = (f"kept as a download on this repo's releases page: {kept_at}" if kept_at else
             f"no copy kept yet (the upload failed; tried again next run); see {LIST}")
    return (f"{HEADER}: {size} bytes, sha256 {sha256} -- over govbot's {mib(LIMIT)} limit for refs/govbot/files; "
            f"{where}. This text was read from it when it was downloaded.\n")


def asset_name(sha256: str, name: str) -> str:
    """The release asset's name: 16 hex digits of the sha256 and the file's name, in characters GitHub keeps."""
    safe = re.sub(r"[^A-Za-z0-9._-]+", "_", Path(name or "original").name).strip("._") or "original"
    return f"{sha256[:16]}-{safe[:180]}"


def workspace_of(bill_dir: Path) -> Optional[Path]:
    """The data repo a bill folder is in (the folder holding country:us), or None."""
    parts = Path(bill_dir).resolve().parts
    return Path(*parts[:parts.index("country:us")]) if "country:us" in parts else None


def bill_of(bill_dir: Path) -> Optional[str]:
    """The bill's folder relative to its repo (country:us/state:<st>/sessions/<s>/bills/<bill>), or None."""
    ws = workspace_of(bill_dir)
    return Path(bill_dir).resolve().relative_to(ws).as_posix() if ws else None


_ENTRIES = {}  # workspace -> ((mtime_ns, size), lines): the list is read once, and again only when it changed


def entries(workspace: Path) -> list:
    """The list's lines. One that doesn't parse (a conflict marker, a cut line) is skipped with an ::error:: naming
    its line number, so one bad line never stops extract or the builder; it stays in the file, and the save's merge
    keeps it as it is (merge_list.jq), until a person fixes it."""
    path = Path(workspace) / LIST
    if not path.exists():
        return []
    st = path.stat()
    key, got = _ENTRIES.get(str(path), (None, None))
    if key != (st.st_mtime_ns, st.st_size):
        got = []
        for n, x in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
            if not x.strip():
                continue
            try:
                e = json.loads(x)
            except ValueError as err:
                e = err
            if isinstance(e, dict):
                got.append(e)
            else:
                print(f"::error::{LIST} line {n} isn't a JSON object ({e if isinstance(e, ValueError) else type(e).__name__}): "
                      "skipped; a person needs to fix it")
        _ENTRIES[str(path)] = ((st.st_mtime_ns, st.st_size), got)
    return got


def is_kept(entry: Optional[dict]) -> bool:
    """A copy is kept, and checked: by GitHub's sha256 digest of the asset, or by its size where GitHub gave none."""
    return bool(entry and entry.get("kept_at") and (entry.get("kept_sha256_verified") is True or
                                                   entry.get("kept_verified_by") in ("sha256", "size")))


def files_path(bill_dir: Path, name: str) -> Optional[str]:
    """The path in refs/govbot/files of a bill's file `name` (as under its files/: "x.pdf", "documents/x.pdf")."""
    bill = bill_of(bill_dir)
    return f"{bill}/files/{name}" if bill else None


def listed(bill_dir: Path, url: Optional[str], path: Optional[str] = None) -> Optional[dict]:
    """The newest LIST entry for this bill's link or path, or None."""
    ws, bill = workspace_of(bill_dir), bill_of(bill_dir)
    if not ws:
        return None
    found = [e for e in entries(ws) if e.get("bill") == bill and
             ((url and e.get("url") == url) or (path and e.get("path") == path))]
    return found[-1] if found else None


def text_sha(text_file: Path) -> Optional[str]:
    """The sha256 a text's HEADER line names (the original it was read from), or None when it has none."""
    try:
        with open(text_file, encoding="utf-8", errors="replace") as f:
            for _, ln in zip(range(30), f):
                m = re.match(rf"^{HEADER}: \d+ bytes, sha256 ([0-9a-f]{{64}})", ln)
                if m:
                    return m.group(1)
    except OSError:
        pass
    return None


def holds(bill_dir: Path, url: Optional[str], path: Optional[str], text_file: Path) -> bool:
    """Whether extract holds a version whose original is over LIMIT: its newest entry's copy is kept, and either
    there was no text to read from it (text_kept false) or its text is here, read from those bytes."""
    e = listed(bill_dir, url, path)
    if not is_kept(e):
        return False
    if not e.get("text_kept"):
        return True  # the kept copy is all there is: downloading it again gives no text
    return text_file.exists() and text_sha(text_file) in (None, e.get("sha256"))


def not_kept(bill_dir: Path) -> list:
    """The links of this bill's listed originals with no copy kept yet (their newest line): extract takes the bill
    down the full path again for them. A line with no link (a file the guard found that no link of the bill's
    names) can't be fetched again; its file waits in SPOOL (retry_spooled)."""
    ws, bill = workspace_of(bill_dir), bill_of(bill_dir)
    if not ws:
        return []
    newest = {}
    for e in entries(ws):
        if e.get("bill") == bill and e.get("url"):
            newest[e["url"]] = e
    return [u for u, e in newest.items() if not is_kept(e)]


def spool_dir(workspace: Path) -> Path:
    """SPOOL in the checkout's git folder (it stays between runs where the checkout does, as on a self-hosted
    runner; it is never committed or pushed)."""
    r = subprocess.run(["git", "-C", str(workspace), "rev-parse", "--absolute-git-dir"], capture_output=True, text=True)
    git_dir = Path(r.stdout.strip()) if r.returncode == 0 and r.stdout.strip() else Path(workspace) / ".git"
    return git_dir / SPOOL


def spool(workspace: Path, path: str, file: Path) -> Path:
    """Move a file the guard refused out of the scratch folder (so the builder never sees it) into SPOOL, at its
    path in refs/govbot/files. Returns where it is now."""
    import shutil
    dest = spool_dir(workspace) / path
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.move(str(file), str(dest))
    _SPOOLED_NOW.add(str(dest))
    return dest


_SPOOLED_NOW = set()  # spooled this run: retry_spooled leaves them to the next run


def retry_spooled(workspace: Path) -> list:
    """Upload again the files a guard spooled in an earlier run whose copy isn't kept yet; a file whose copy is kept
    goes from SPOOL. Returns the bills with a copy kept now (their substance lines are to be built again)."""
    root = spool_dir(workspace)
    kept = []
    if not root.is_dir():
        return kept
    for f in sorted(p for p in root.rglob("*") if p.is_file()):
        if str(f) in _SPOOLED_NOW:
            continue
        path = f.relative_to(root).as_posix()
        bill = path.split("/files/", 1)[0]
        e = listed(Path(workspace) / bill, None, path)
        if is_kept(e) and e.get("sha256") == sha256_of(f):
            f.unlink()
            continue
        e = e or {}
        got = record(Path(workspace) / bill, url=e.get("url"), version=e.get("version"), media_type=e.get("media_type"),
                     size=f.stat().st_size, sha256=sha256_of(f), text_kept=bool(e.get("text_kept")),
                     found_by=e.get("found_by") or "files guard", path=path, file=f, spooled=f)
        if is_kept(got) and bill not in kept:
            kept.append(bill)
    return kept


class KeepFailed(Exception):
    pass


class Releases:
    """The data repo's RELEASE_TAG release, through GitHub's REST API with the workflow's token."""

    def __init__(self, repo: str, token: str, http=None, api: Optional[str] = None):
        if http is None:
            import requests
            http = requests.Session()
        self.repo, self.token, self.http = repo, token, http
        self.api = (api or os.environ.get("GITHUB_API_URL") or "https://api.github.com").rstrip("/")
        self._release = None

    def _req(self, method, url, expect, timeout=60, **kw):
        headers = {"Authorization": f"Bearer {self.token}", "Accept": "application/vnd.github+json",
                   "X-GitHub-Api-Version": "2022-11-28", **kw.pop("headers", {})}
        r = self.http.request(method, url, headers=headers, timeout=timeout, **kw)
        if r.status_code not in expect:
            raise KeepFailed(f"{method} {url.split('?')[0]}: HTTP {r.status_code} {(r.text or '')[:200]}")
        return r

    def release(self) -> dict:
        """The release, made on first use: tag RELEASE_TAG on the default branch's commit, a prerelease that is
        never the latest. Never edited afterwards; one that isn't a prerelease any more (or is a draft) is used
        by nobody, and refused."""
        if self._release:
            return self._release
        url = f"{self.api}/repos/{self.repo}/releases/tags/{RELEASE_TAG}"
        r = self._req("GET", url, (200, 404))
        if r.status_code == 404:
            branch = self._req("GET", f"{self.api}/repos/{self.repo}", (200,)).json()["default_branch"]
            r = self._req("POST", f"{self.api}/repos/{self.repo}/releases", (201, 422), json={
                "tag_name": RELEASE_TAG, "target_commitish": branch, "name": "Originals too big for git (over 95 MiB)",
                "body": RELEASE_BODY, "draft": False, "prerelease": True, "make_latest": "false"})
            if r.status_code == 422:  # made meanwhile by another run
                r = self._req("GET", url, (200,))
        rel = r.json()
        if rel.get("draft") or not rel.get("prerelease"):
            raise KeepFailed(f"the {RELEASE_TAG} release isn't a published prerelease any more; govbot doesn't "
                             "change it, so nothing was uploaded (a person has to look)")
        self._release = rel
        return rel

    def assets(self, rel: dict) -> list:
        out, page = [], 1
        while True:
            got = self._req("GET", f"{self.api}/repos/{self.repo}/releases/{rel['id']}/assets?per_page=100&page={page}",
                            (200,)).json()
            out += got
            if len(got) < 100:
                return out
            page += 1

    @staticmethod
    def checked_by(asset: dict) -> str:
        return "sha256" if asset.get("digest") else "size"

    @staticmethod
    def matches(asset: dict, size: int, sha256: str) -> bool:
        digest = asset.get("digest")
        return asset.get("state") == "uploaded" and asset.get("size") == size and (not digest or digest == f"sha256:{sha256}")

    def keep(self, name: str, size: int, sha256: str, data: Optional[bytes] = None, file: Optional[Path] = None) -> dict:
        """Upload the file as asset `name` unless the same bytes are there already. {kept_at, by, note}: by is
        "sha256" when GitHub's digest of the asset matched, "size" when GitHub gave no digest."""
        rel = self.release()
        for a in self.assets(rel):
            if a.get("name") != name:
                continue
            if self.matches(a, size, sha256):
                return {"kept_at": a["browser_download_url"], "by": self.checked_by(a), "note": "already on the release"}
            if a.get("state") == "uploaded":
                raise KeepFailed(f"the release has an asset named {name} with other bytes ({a.get('size')} bytes, "
                                 f"{a.get('digest') or 'no digest'}); it is never replaced")
            # an upload that never finished: not a copy of anything, so it goes and the upload is made again
            self._req("DELETE", f"{self.api}/repos/{self.repo}/releases/assets/{a['id']}", (204, 404))
        upload = rel["upload_url"].split("{", 1)[0]
        if data is None:
            body = open(file, "rb")
        elif isinstance(data, memoryview):  # a body over LIMIT, mapped from its temporary file: sent from there
            body = data.obj if hasattr(data.obj, "read") else io.BytesIO(data)
            body.seek(0)
        else:
            body = data
        try:
            r = self._req("POST", f"{upload}?name={name}", (201,), timeout=(30, max(600, size // 1_000_000 * 2)),
                          data=body, headers={"Content-Type": "application/octet-stream", "Content-Length": str(size)})
        finally:
            if data is None:
                body.close()
        a = r.json()
        if not self.matches(a, size, sha256):
            self._req("DELETE", f"{self.api}/repos/{self.repo}/releases/assets/{a['id']}", (204, 404))
            raise KeepFailed(f"the uploaded asset doesn't match ({a.get('size')} bytes, {a.get('digest') or 'no digest'}, "
                             f"state {a.get('state')}); it was deleted, and the next run tries again")
        return {"kept_at": a["browser_download_url"], "by": self.checked_by(a), "note": "uploaded"}


_KEEPERS = {}


def keeper_for(workspace: Path):
    """(Releases for the data repo checked out at `workspace`, or None; why not). The token is the workflow's
    (GOVBOT_RELEASE_TOKEN, set by the action from its github-token input), the repo its origin on github.com."""
    ws = str(Path(workspace).resolve())
    if ws not in _KEEPERS:
        token = os.environ.get("GOVBOT_RELEASE_TOKEN")
        origin = subprocess.run(["git", "-C", ws, "remote", "get-url", "origin"], capture_output=True,
                                text=True).stdout.strip()
        m = re.match(r"^(?:https://(?:[^@/]+@)?github\.com/|git@github\.com:)([\w.-]+/[\w.-]+?)(?:\.git)?/?$", origin)
        if not token:
            _KEEPERS[ws] = (None, "no token (GOVBOT_RELEASE_TOKEN isn't set)")
        elif not m:
            _KEEPERS[ws] = (None, f"origin isn't a github.com repo ({shown(origin) or 'none'})")
        else:
            _KEEPERS[ws] = (Releases(m.group(1), token), None)
    return _KEEPERS[ws]


def shown(url: str) -> str:
    """A URL as it may be written anywhere (a log, a committed file): no user or password, no query or fragment."""
    url = re.sub(r"^([a-z][a-z0-9+.-]*://)[^@/]*@", r"\1", url.strip(), flags=re.I)  # https://user:token@host/...
    url = re.sub(r"^[^@/:]+@(?=[^/]+:)", "", url)  # git@host:path
    return re.split(r"[?#]", url, 1)[0]


def now() -> str:
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def summary(text: str):
    """A line in the GitHub step summary, when there is one."""
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if path:
        with open(path, "a", encoding="utf-8") as f:
            f.write(text + "\n")


def _errors(ws: Path, key: str, failure: Optional[dict], counted: bool = True) -> int:
    """Record (or, with None, clear) a file whose copy couldn't be kept in ERRORS; returns its tries so far. Not
    counted: no upload was tried (nothing set up to try it with), so it isn't a try."""
    path = Path(ws) / ERRORS
    try:
        errs = json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}
    except ValueError:
        print(f"::error::{ERRORS} doesn't parse: written again from this run's failures")
        errs = {}
    if not isinstance(errs, dict):
        errs = {}
    if failure is None:
        if key not in errs:
            return 0
        errs.pop(key)
        tries = 0
    else:
        old = errs.get(key) or {}
        tries = old.get("tries", 0) + (1 if counted else 0)
        errs[key] = {**failure, "tries": tries, "first_failed_at": old.get("first_failed_at") or failure["last_failed_at"]}
    if errs:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(errs, indent=2, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")
    else:
        path.unlink(missing_ok=True)
    return tries


def record(bill_dir: Path, *, url: Optional[str], version: Optional[str], media_type: Optional[str], size: int,
           sha256: str, text_kept: bool, found_by: str = "extract", path: Optional[str] = None,
           data=None, file: Optional[Path] = None, spooled: Optional[Path] = None, keeper=None) -> dict:
    """Keep a copy of the file (data: its bytes, or file: where it is) on the release, unless its line already says
    it's kept, and list it. Returns its newest line. spooled: the file is in SPOOL, and goes from there once its
    copy is kept. keeper: a Releases (tests); by default the repo's own (keeper_for)."""
    ws, bill = workspace_of(bill_dir), bill_of(bill_dir)
    if not ws:
        raise ValueError(f"{bill_dir} isn't in a data repo (no country:us folder above it)")
    key = lambda e: (e.get("bill"), e.get("url"), e.get("sha256"), e.get("path"))
    name = asset_name(sha256, path or (url or "").split("?")[0].rsplit("/", 1)[-1])
    entry = {"bill": bill, "version": version, "url": url, "path": path, "media_type": media_type, "bytes": size,
             "sha256": sha256, "limit_bytes": LIMIT, "text_kept": text_kept, "found_by": found_by, "seen_at": now(),
             "asset": name, "kept_at": None, "kept_sha256_verified": False, "kept_verified_by": None}
    same = [e for e in entries(ws) if key(e) == key(entry)]
    if same and is_kept(same[-1]):
        if spooled:
            Path(spooled).unlink(missing_ok=True)
        return same[-1]
    # the newest line for this link or path, when it has no copy either: a failed retry isn't written again, even
    # for other bytes (a page that changes at every download would otherwise add a line every run)
    prev = listed(bill_dir, url, path)
    waiting = prev if prev is not None and not is_kept(prev) else None
    why = None
    if keeper is None:
        keeper, why = keeper_for(ws)
    tried = keeper is not None  # else not set up: no token, or origin isn't on github.com (why says which)
    if keeper is not None:
        try:
            got = keeper.keep(name, size, sha256, data=data, file=file)
            entry.update(kept_at=got["kept_at"], kept_sha256_verified=got["by"] == "sha256", kept_verified_by=got["by"])
            print(f"   📦 kept on the repo's {RELEASE_TAG} release ({got['note']}): {got['kept_at']}")
        except Exception as e:  # any failure: not kept, said loudly below, tried again next run
            why = f"{type(e).__name__}: {e}"
    label = f"{bill}: {path or url} ({size} bytes, sha256 {sha256[:16]})"
    if is_kept(entry):
        _errors(ws, "|".join(str(x) for x in key(entry)), None)
        if waiting is not None and key(waiting) != key(entry):
            _errors(ws, "|".join(str(x) for x in key(waiting)), None)  # the same link, kept now with its new bytes
        if spooled:
            Path(spooled).unlink(missing_ok=True)
    else:
        retried = ("every run, until kept" if url else
                   "from the checkout's spool, every run where the checkout stays (a self-hosted runner)" if spooled else
                   "not by itself (no link to fetch it from again)")
        # counted under the link's first line with no copy, so a page whose bytes change still reaches the alarm
        tries = _errors(ws, "|".join(str(x) for x in key(waiting or entry)), {
            "bill": bill, "url": url, "path": path, "bytes": size, "sha256": sha256, "asset": name,
            "last_failed_at": entry["seen_at"], "last_error": why, "retried": retried,
            **({} if tried else {"not_configured": True})}, counted=tried)
        alarm = f" It has failed {tries} times: a person needs to look." if tried and tries >= ALARM_AFTER else ""
        what = (f"The upload to the {RELEASE_TAG} release failed ({why})" if tried else
                f"Keeping copies isn't configured here ({why}), so no upload was tried")
        print(f"::error::An original too big for git has no copy kept: {label}. {what}.{alarm} Listed in {ERRORS}; "
              + ("the bill is extracted again next run." if url else f"tried again: {retried}."))
        summary(f"- ❌ Original too big for git, no copy kept ({f'try {tries}' if tried else 'not configured'}): "
                f"{label}: {why}.{alarm}")
    if not is_kept(entry) and (same or waiting is not None):
        return same[-1] if same else waiting  # an earlier line says there's no copy yet: not written again
    out = Path(ws) / LIST
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists() and out.stat().st_size and not out.read_bytes().endswith(b"\n"):
        with open(out, "a", encoding="utf-8") as f:
            f.write("\n")  # a cut last line stays its own line
    with open(out, "a", encoding="utf-8") as f:
        f.write(json.dumps(entry, ensure_ascii=False) + "\n")
    _ENTRIES.pop(str(out), None)
    return entry


def sha256_of(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()
