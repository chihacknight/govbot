"""govbot extract in a fresh repo (two-branch mode): originals in refs/govbot/files (`files`), data and substance.jsonl
on main.

Per bill (process_bills_in_batch):
1. the skip check reads main only: the timestamps as before, plus "the bill has a substance.jsonl" in place of
   "its files/ has an _extracted.txt" (main has no files/);
2. the bill's own files/ is materialised from the blobless view of `files` (files_branch.py) into a scratch
   folder, and extract runs on it unchanged: its "already have this document" check works as before;
3. what extract left there is recorded in the view (never a deletion).

Every BUILD_EVERY bills, at each checkpoint and at the end (flush): the substance builder
(actions/substance/build.py) builds those bills' substance.jsonl from the scratch folder, with --carry-over
for the lines CI can't make again; then the `files` commit is made; only then is each substance.jsonl copied
into its bill's folder on main, so main never points at an original that isn't committed on `files`; then the
scratch copies are deleted (disk use stays at BUILD_EVERY bills, not the whole session: MA's originals are
27.5 GB on a ~14 GB runner).

A bill's extraction stamp (metadata.json's _processing: text_extraction_latest_update, or the unavailable
record) is written only in the flush that builds its substance.jsonl, just before the build (the builder reads
it): a run that stops before then leaves no stamp, so the next run handles the bill again. While a flush runs,
the stamped files are listed in UNBUILT; on any failure they're put back, and scripts/save.sh puts back any it
still finds listed (a run killed outright), so a stamp is never saved without its bill's substance.

Rebuilds for our own changes (trigger 2): states.json names a rebuild token per state ("rebuild") and one for every
state ("_rebuild"), changed in the PR that changes the settings or the builder. Each bill built records the token
of the run that built it (metadata.json's _processing.substance_rebuild, written in the flush, like the stamps).
A bill extract would skip whose recorded token isn't this run's is rebuilt only: its files/ materialised from
`files` and its substance.jsonl built again, nothing downloaded and its extraction stamps left as they are. The
token is read from this run's own checkout, the one whose builder and settings build the bill, so a run started
before a merge records the old token, and the next run rebuilds what it built. No token anywhere is "": bills that
never recorded one aren't rebuilt for it. A token is a string (every session of the state) or {session: token}, with
"*" for the sessions not named: {"*": "<the string it was>", "222": "<new>"} rebuilds session 222 only, recorded as
'nj/222:<new>'. A session with no token of its own, and no "*", has none.

A rebuild downloads nothing, but it may find versions in the bill's metadata that `files` holds no copy of (a
version the scraper added, or a corrected URL, with no new action). Those bills are marked in the flush: their
text_extraction_from_content_update becomes VERSIONS_NOT_HELD, which differs from any content_latest_update, so the
next normal extract takes them down the full path, with its usual pacing and failure handling, and its stamp puts
the real value back. A bill marked unavailable isn't marked: its own 15-day recheck covers it.

Every CHECKPOINT_SECONDS (the old background loop's 30 minutes) the flush is followed by scripts/save.sh, which
pushes `files` before main and main only if `files` went through. The action's last step runs save.sh once more.
"""
import collections
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import List, Optional

from .files_branch import FilesView, Refused

SUBSTANCE = Path(__file__).resolve().parents[2] / "substance"  # actions/substance
BUILD_EVERY = int(os.environ.get("EXTRACT_BUILD_EVERY", 100))
CHECKPOINT_SECONDS = int(os.environ.get("EXTRACT_CHECKPOINT_SECONDS", 1800))
# The builder runs in extract's own environment (with actions/substance/requirements.txt added); another
# Python only for local tests whose environments are split.
BUILDER_PYTHON = os.environ.get("SUBSTANCE_PYTHON") or sys.executable
# The substance settings whose rebuild tokens this run records: its own checkout's (EXTRACT_STATES_JSON: tests only)
STATES_JSON = Path(os.environ.get("EXTRACT_STATES_JSON") or SUBSTANCE / "states.json")
REBUILD_KEY = "substance_rebuild"  # in metadata.json's _processing: the token the bill's substance.jsonl was built under
# text_extraction_from_content_update of a bill whose rebuild found versions it doesn't hold: the next normal extract
# fetches them (text_extraction.should_skip_bill_for_text_extraction)
VERSIONS_NOT_HELD = "versions-not-held"
UNBUILT = "extract-unbuilt.txt"  # in the view's folder: the metadata.json files a flush has stamped, until it ends
BILL_RE = re.compile(r"^country:us/state:([^/]+)/sessions/([^/]+)/bills/([^/]+)$")


def _token_value(v, where: str):
    """A token as states.json gives it: a string, or {session or "*": string}; nothing is ""."""
    if isinstance(v, dict):
        bad = [k for k, x in v.items() if not isinstance(x, str)]
        if bad:
            raise ValueError(f"states.json {where}: every per-session token must be a string ({bad})")
        return {str(k): x for k, x in v.items()}
    if v is not None and not isinstance(v, str):
        raise ValueError(f"states.json {where}: a token is a string or {{session: token}}, not {v!r}")
    return v or ""


def rebuild_tokens(path: Path = None) -> dict:
    """{state: its rebuild token, "": the token for every state} from states.json ("" where there is none). A token
    is a string or {session: string, "*": string for the sessions not named}."""
    s = json.loads(Path(path or STATES_JSON).read_text(encoding="utf-8"))
    tokens = {st: _token_value(v.get("rebuild"), f"{st}.rebuild")
              for st, v in s.items() if not st.startswith("_") and isinstance(v, dict)}
    tokens[""] = _token_value(s.get("_rebuild"), "_rebuild")
    return tokens


def rebuild_token(tokens: dict, st: str, session: str = "") -> str:
    """The token a bill of this state and session is built under: 'all:<every state's>' and '<st>:<its own>', those
    set; a session's own token (not "*") is named with it: 'all/<session>:...', '<st>/<session>:...'."""
    parts = []
    for scope, v in (("all", tokens.get("", "")), (st, tokens.get(st, ""))):
        if isinstance(v, dict):
            if session in v:
                scope, v = f"{scope}/{session}", v[session]
            else:
                v = v.get("*", "")
        if v:
            parts.append(f"{scope}:{v}")
    return " ".join(parts)


def recorded_token(metadata_file: Path) -> str:
    with open(metadata_file, "r", encoding="utf-8") as f:
        return str((json.load(f).get("_processing") or {}).get(REBUILD_KEY) or "")


class StepFailed(Exception):
    """The builder or a save failed: extract stops, and what was flushed before stays committed."""


class TwoBranch:
    def __init__(self, workspace: Path, view: FilesView, scratch: Path, made_by: Optional[str] = None,
                 save_script: Optional[Path] = None, save_args: Optional[List[str]] = None,
                 build_every: int = BUILD_EVERY, checkpoint_seconds: int = CHECKPOINT_SECONDS, tokens: dict = None):
        self.workspace = Path(workspace).resolve()
        self.view = view
        self.scratch = Path(scratch)
        self.made_by = made_by
        self.save_script = save_script
        self.save_args = save_args or []
        self.build_every = build_every
        self.checkpoint_seconds = checkpoint_seconds
        self.touched: List[str] = []  # bills handled since the last flush, in order
        self.stamps = {}  # bill -> what extract would have written in its metadata.json, held until the flush
        self.last_save = time.monotonic()
        self.counts = collections.Counter()
        self.tokens = rebuild_tokens() if tokens is None else tokens  # read once: one run, one set of settings
        self.not_held = set()  # bills a rebuild found versions of that files doesn't hold: marked in the flush

    def rel(self, metadata_file: Path) -> str:
        bill = Path(metadata_file).parent.resolve().relative_to(self.workspace).as_posix()
        if not BILL_RE.match(bill):
            raise Refused(f"{bill} isn't a bill folder (country:us/state:<st>/sessions/<session>/bills/<bill>)")
        return bill

    def token_for(self, metadata_file: Path) -> str:
        st, session, _ = BILL_RE.match(self.rel(metadata_file)).groups()
        return rebuild_token(self.tokens, st, session)

    def needs_rebuild(self, metadata_file: Path) -> bool:
        """Built under another token than this run's (or none, once a token is set): its settings changed."""
        return recorded_token(metadata_file) != self.token_for(metadata_file)

    def record_token(self, metadata_file: Path):
        """Called in the flush, after the stamps: this run's token on a bill it builds (only if it differs, so a
        bill built under it already is left as it is)."""
        token = self.token_for(metadata_file)
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)
        proc = metadata.get("_processing") or {}
        if str(proc.get(REBUILD_KEY) or "") == token:
            return
        if token:
            proc[REBUILD_KEY] = token
        else:  # every token taken out of states.json: the bill is built under none
            proc.pop(REBUILD_KEY, None)
        metadata["_processing"] = proc
        with open(metadata_file, "w", encoding="utf-8") as f:
            json.dump(metadata, f, indent=2)

    def fetch_later(self, metadata_file: Path):
        """A rebuild found versions of the bill that files doesn't hold: the flush marks it for the next extract."""
        self.not_held.add(self.rel(metadata_file))

    def mark_not_held(self, metadata_file: Path):
        """Called in the flush, after the token: the next normal extract takes the bill down the full path."""
        with open(metadata_file, "r", encoding="utf-8") as f:
            metadata = json.load(f)
        proc = metadata.get("_processing") or {}
        proc["text_extraction_from_content_update"] = VERSIONS_NOT_HELD
        metadata["_processing"] = proc
        with open(metadata_file, "w", encoding="utf-8") as f:
            json.dump(metadata, f, indent=2)

    def files_dir(self, metadata_file: Path) -> Path:
        """The folder extract works in for this bill: its files/ as on `files`, in the scratch folder."""
        return self.view.materialize(self.rel(metadata_file), self.scratch)

    def done(self, metadata_file: Path, stamp=None):
        """Extract has handled the bill (whatever came of it): record its files, hold its stamp (a function
        writing metadata.json's _processing) for the flush, and flush or save when due."""
        bill = self.rel(metadata_file)
        self.view.record(bill, self.scratch / bill / "files")
        if stamp is not None:
            self.stamps[bill] = stamp
        if bill not in self.touched:
            self.touched.append(bill)
        try:
            if len(self.touched) >= self.build_every:
                self.flush()
            if time.monotonic() - self.last_save >= self.checkpoint_seconds:
                self.checkpoint()
        except (StepFailed, Refused):
            raise
        except Exception as e:  # anything else while building, committing or saving stops extract too
            raise StepFailed(f"{type(e).__name__} while saving extract's work: {e}") from e

    def dropped(self, metadata_file: Path):
        """Extract raised on the bill: nothing of it is recorded (a half-written file is never committed)."""
        try:
            bill = self.rel(metadata_file)
        except Refused:
            return
        if bill not in self.touched:
            self.stamps.pop(bill, None)
            self.not_held.discard(bill)
            self.view.release(bill, self.scratch)

    def flush(self):
        if not self.touched:
            return
        groups = collections.defaultdict(list)
        for bill in self.touched:
            st, sess, name = BILL_RE.match(bill).groups()
            groups[(st, sess)].append(name)
        journal = self.view.git_dir / UNBUILT
        before = {b: (self.workspace / b / "metadata.json").read_bytes() for b in self.touched}
        journal.write_text("".join(f"{b}/metadata.json\n" for b in self.touched), encoding="utf-8")
        try:
            self._flush(groups)
        except BaseException:  # a failure, Ctrl-C or SIGTERM: no stamp stays without its substance
            for b, data in before.items():
                (self.workspace / b / "metadata.json").write_bytes(data)
            journal.unlink(missing_ok=True)
            raise
        journal.unlink(missing_ok=True)
        for bill in self.touched:
            self.view.release(bill, self.scratch)
            self.not_held.discard(bill)
        self.touched = []

    def _flush(self, groups):
        for bill in self.touched:
            stamp = self.stamps.pop(bill, None)
            if stamp is not None:
                stamp()
            self.record_token(self.workspace / bill / "metadata.json")
            if bill in self.not_held:
                self.mark_not_held(self.workspace / bill / "metadata.json")
                self.counts["marked_not_held"] += 1
        with tempfile.TemporaryDirectory() as out:
            for (st, sess), names in groups.items():
                self.build(Path(out), st, sess, names)
            commit = self.view.commit(
                f"Extract: originals and texts for {len(self.touched)} bill(s)\n\n{self.made_by or ''}".rstrip() + "\n",
                readme=self.readme() if self.view.pending and not self.view.tip else None)
            self.counts["files_commits"] += commit is not None
            for (st, sess), names in groups.items():
                for name in names:
                    src = Path(out) / f"{st}-{sess}" / st / sess / name / "substance.jsonl"
                    shutil.copyfile(src, self.workspace / f"country:us/state:{st}/sessions/{sess}/bills/{name}" / "substance.jsonl")
            self.counts["substance_written"] += len(self.touched)

    def build(self, out: Path, st: str, sess: str, names: List[str]):
        bills = out / f"{st}-{sess}.bills"
        bills.write_text("".join(f"{n}\n" for n in names), encoding="utf-8")
        cmd = [BUILDER_PYTHON, "-I", str(SUBSTANCE / "build.py"), st, "--repo", str(self.workspace),
               "--out", str(out / f"{st}-{sess}"), "--session", sess, "--originals-on", "files",
               "--files-root", str(self.scratch), "--bills", str(bills), "--carry-over"]
        if self.made_by:
            cmd += ["--made-by", self.made_by]
        r = subprocess.run(cmd, capture_output=True, text=True)
        print(r.stdout.rstrip())
        if r.returncode:
            raise StepFailed(f"the substance builder failed for {st} {sess} ({len(names)} bills); nothing of these "
                             f"bills was committed: {r.stderr.strip()[-3000:]}")

    def readme(self) -> bytes:
        """The new refs/govbot/files's README: lean's text, titled from main's README, named from origin."""
        sys.path.insert(0, str(SUBSTANCE))
        import lean  # noqa: E402
        import sessions  # noqa: E402
        head = (self.workspace / "README.md").read_text(encoding="utf-8") if (self.workspace / "README.md").exists() else ""
        m = re.match(r"# (.+)\n", head)
        if not m:
            raise Refused("main's README.md doesn't start with a '# ' heading to title the originals' README")
        origin = subprocess.run(["git", "-C", str(self.workspace), "remote", "get-url", "origin"],
                                capture_output=True, text=True).stdout.strip()
        github = re.sub(r"\.git$", "", re.sub(r"^.*github\.com[:/]", "", origin))
        if not re.fullmatch(r"[\w.-]+/[\w.-]+", github):
            raise Refused(f"can't tell the GitHub repo from origin ({origin!r}) for the originals' README")
        held = {BILL_RE.match(b).groups()[:2] for b in self.touched}
        rel_base = sessions.bills_base(*held.pop()) if len(held) == 1 else None
        return lean.files_readme(m.group(1), github, rel_base, has_documents=False)

    def checkpoint(self):
        self.flush()
        if self.save_script:
            r = subprocess.run(["bash", str(self.save_script), *self.save_args], cwd=self.workspace)
            if r.returncode:
                raise StepFailed(f"saving failed (scripts/save.sh exited {r.returncode}); see its output above")
            self.counts["saves"] += 1
        self.last_save = time.monotonic()

    def finish(self):
        """The end of extract's loop: everything handled is built and committed (the action's last step saves)."""
        self.flush()
