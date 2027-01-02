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
'nj/222:<new>'. A map without "*" is refused: it would change every other session's token, and rebuild them all.

Rebuilds come after the normal work: the loop only collects them, and the new and changed bills are flushed first,
so a rebuild can't hold them up. If the builder fails on a batch of rebuilds, its bills are built again one at a
time; a bill that still fails keeps its old substance.jsonl and is marked with the token
(_processing.substance_rebuild_failed): it's an error the night it fails, and isn't tried again until the token
changes or the bill does (a normal extract that builds it clears the mark). A failure that isn't the bill's fault
(out of memory, a full disk, a mistake in the new settings) must not mark bills, so a bill is marked only after a
control build: one other bill of its session, built into a temporary folder (nothing committed, no stamp), to see
that the builder works. For it: the last bill of the session built this run, else one recorded under this run's
token, else another, up to CONTROL_TRIES of them. A control builds: the failure is the bill's, and it's marked. They
all fail, or the session has no other bill: extract stops with an error and marks nothing, and the next run tries
again. A builder killed by a signal (an OOM kill, or the job's stop reaching it first) stops extract at once, marking
nothing. And at most MAX_MARKS_PER_TOKEN bills are marked under one token, over all its runs: a mistake that breaks
only some bills (a bad pattern in a rule only bills with text reach) would otherwise mark them all, with later nights
green. Past that, extract stops with an error every night until the settings are fixed and the token changed.

A rebuild downloads nothing, but it may find versions in the bill's metadata that `files` holds no copy of (a
version the scraper added, or a corrected URL, with no new action). Those bills are marked in the flush (a stamp,
held like extract's): their text_extraction_from_content_update becomes VERSIONS_NOT_HELD, which differs from any
content_latest_update, so the next normal extract takes them down the full path once, with its usual pacing and
failure handling, and its stamp puts the real value back. It tries once: if that download fails but the bill holds
another version, the bill counts as extracted and the mark is gone; the version waits for the bill to change or
the next token. A bill marked unavailable isn't marked: its own 15-day recheck covers it.

Every CHECKPOINT_SECONDS (the old background loop's 30 minutes) the flush is followed by scripts/save.sh, which
pushes `files` before main and main only if `files` went through. The action's last step runs save.sh once more.
"""
import collections
import datetime
import hashlib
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
REBUILD_FAILED_KEY = "substance_rebuild_failed"  # ...and the token a rebuild of it failed under (not tried again for it)
# text_extraction_from_content_update of a bill whose rebuild found versions it doesn't hold: the next normal extract
# fetches them (text_extraction.should_skip_bill_for_text_extraction)
VERSIONS_NOT_HELD = "versions-not-held"
# The builder's check flags (check.py: documents no rule matches, texts mostly unread, braces...): each is a
# ::warning:: in the log, and kept here for FLAG_NIGHTS nights, beside format's .windycivi/errors files. Nothing
# reads this file yet: it is there for a reader (the daily digest could, as it reads vote_key_changes.json). A
# night has one entry per note no document rule matches, its counts added up over the night's batches, and one per
# other flag kind (check.py's flag_kinds); the file is removed when no entry is left in it.
FLAGS_FILE = Path(".windycivi/errors/substance_flags.json")
FLAG_NIGHTS = 7


def workflow_escape(text: str) -> str:
    """A ::warning:: message as GitHub reads it: '%', CR and LF escaped, so a flag quoting outside text (a link)
    can't end the message and start a workflow command of its own."""
    return str(text).replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


UNBUILT = "extract-unbuilt.txt"  # in the view's folder: the metadata.json files a flush has stamped, until it ends
CONTROL_TRIES = 3  # a bill's rebuild failed: this many other bills failing too is the builder, not the bill
# At most this many bills marked substance_rebuild_failed under one token, this run and earlier ones together. More
# is a settings or builder mistake that breaks only some bills (a control shows the builder works on one bill, not on
# bills like the one that failed): extract stops with an error, and the rest stay unmarked for the next run.
MAX_MARKS_PER_TOKEN = int(os.environ.get("EXTRACT_MAX_MARKS", 10))
BILL_RE = re.compile(r"^country:us/state:([^/]+)/sessions/([^/]+)/bills/([^/]+)$")


def _token_value(v, where: str):
    """A token as states.json gives it: a string, or {session or "*": string}; nothing is ""."""
    if isinstance(v, dict):
        bad = [k for k, x in v.items() if not isinstance(x, str)]
        if bad:
            raise ValueError(f"states.json {where}: every per-session token must be a string ({bad})")
        if "*" not in v:
            raise ValueError(f'states.json {where}: a per-session token needs "*" for the sessions not named (the '
                             f'string it was, or ""); without it every other session\'s token changes')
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


class BuildFailed(StepFailed):
    """The substance builder failed (exited non-zero) on a batch of bills. Killed by a signal, it's a plain
    StepFailed: that's never the bills' fault."""


def mark_versions_not_held(metadata_file: Path):
    """A rebuild's stamp for a bill with versions files doesn't hold: the next normal extract takes it down the
    full path (text_extraction.should_skip_bill_for_text_extraction)."""
    _set_processing(metadata_file, text_extraction_from_content_update=VERSIONS_NOT_HELD)


def _set_processing(metadata_file: Path, **keys):
    """Set (a value) or remove (None) keys of metadata.json's _processing."""
    with open(metadata_file, "r", encoding="utf-8") as f:
        metadata = json.load(f)
    proc = metadata.get("_processing") or {}
    for k, v in keys.items():
        if v is None:
            proc.pop(k, None)
        else:
            proc[k] = v
    metadata["_processing"] = proc
    with open(metadata_file, "w", encoding="utf-8") as f:
        json.dump(metadata, f, indent=2)


class TwoBranch:
    def __init__(self, workspace: Path, view: FilesView, scratch: Path, made_by: Optional[str] = None,
                 save_script: Optional[Path] = None, save_args: Optional[List[str]] = None,
                 build_every: int = BUILD_EVERY, checkpoint_seconds: int = CHECKPOINT_SECONDS):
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
        self.tokens = rebuild_tokens()  # read once: one run, one set of settings
        self.isolate = False  # rebuilding: a batch the builder fails on is built again one bill at a time
        self.rebuild_failed = []  # (bill, why): rebuilds the builder failed on this run, marked with the token
        self.last_built = {}  # (state, session) -> the last bill built this run: the first choice of control bill
        self.control_failed = set()  # control bills the builder failed on this run: not tried as controls again
        self.marks = collections.Counter()  # token -> bills marked substance_rebuild_failed under it (earlier runs too)
        self.flags = []  # (state, session, checks.json) of this run's committed builds, not yet in FLAGS_FILE

    def rel(self, metadata_file: Path) -> str:
        bill = Path(metadata_file).parent.resolve().relative_to(self.workspace).as_posix()
        if not BILL_RE.match(bill):
            raise Refused(f"{bill} isn't a bill folder (country:us/state:<st>/sessions/<session>/bills/<bill>)")
        return bill

    def token_for(self, metadata_file: Path) -> str:
        st, session, _ = BILL_RE.match(self.rel(metadata_file)).groups()
        return rebuild_token(self.tokens, st, session)

    def needs_rebuild(self, metadata_file: Path) -> bool:
        """Built under another token than this run's (or none, once a token is set): its settings changed. Not if a
        rebuild of it already failed under this run's token (rebuild_failed_before)."""
        return recorded_token(metadata_file) != self.token_for(metadata_file) and not self.rebuild_failed_before(metadata_file)

    def rebuild_failed_before(self, metadata_file: Path) -> bool:
        """A rebuild of the bill failed under this run's token, on an earlier run: its old substance.jsonl stays."""
        with open(metadata_file, "r", encoding="utf-8") as f:
            proc = json.load(f).get("_processing") or {}
        token = self.token_for(metadata_file)
        return bool(token) and proc.get(REBUILD_FAILED_KEY) == token and str(proc.get(REBUILD_KEY) or "") != token

    def marked_before(self, metadata_file: Path):
        """Extract skipped a bill whose rebuild failed under this run's token on an earlier run: it counts towards
        MAX_MARKS_PER_TOKEN."""
        self.marks[self.token_for(metadata_file)] += 1

    def record_token(self, metadata_file: Path):
        """Called in the flush, after the stamps: this run's token on a bill it builds (only if it differs, so a
        bill built under it already is left as it is); a built bill's failed-rebuild mark goes."""
        token = self.token_for(metadata_file)
        with open(metadata_file, "r", encoding="utf-8") as f:
            proc = json.load(f).get("_processing") or {}
        if str(proc.get(REBUILD_KEY) or "") == token and REBUILD_FAILED_KEY not in proc:
            return
        # every token taken out of states.json: the bill is built under none
        _set_processing(metadata_file, **{REBUILD_KEY: token or None, REBUILD_FAILED_KEY: None})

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
            self.view.release(bill, self.scratch)

    def flush(self):
        """Build, commit and copy in the bills handled since the last flush. Rebuilding (isolate), a batch the
        builder fails on is built again one bill at a time, and a bill that still fails is left out; it's marked
        only if a control build shows the builder works (control_build; otherwise extract stops, marking nothing)."""
        if not self.touched:
            return
        try:
            self._flush_touched()
        except BuildFailed as e:
            if not self.isolate:
                raise
            bills, self.touched = self.touched, []
            print(f"   ⚠️ The substance builder failed on {len(bills)} rebuild(s); building them one at a time: {e}")
            for i, bill in enumerate(bills):
                self.touched = [bill]
                try:
                    self._flush_touched()  # a builder killed by a signal raises StepFailed: it stops extract here
                except BuildFailed as one:
                    print(f"   ⚠️ {bill}: the builder failed on it alone too: {one}")
                    self.stamps.pop(bill, None)
                    self.view.release(bill, self.scratch)
                    self.touched = bills[i + 1:]  # what's left, if this stops extract
                    metadata_file = self.workspace / bill / "metadata.json"
                    token = self.token_for(metadata_file)
                    if self.marks[token] >= MAX_MARKS_PER_TOKEN:
                        raise StepFailed(
                            f"the substance builder failed on {bill} alone, and {self.marks[token]} bills are marked "
                            f"already for this token ({token}), the most there may be: that many is likely a mistake "
                            "in the settings or the builder that breaks only some bills. No more are marked, and "
                            "extract stops; the rest are tried again next run. Fix the settings and change the "
                            f"token: a new token tries every bill again. The error: {one}") from None
                    self.control_build(bill, str(one))
                    self.touched = []
                    self.marks[token] += 1
                    print(f"   ❌ {bill}: its rebuild failed; its old substance.jsonl stays, and it isn't rebuilt "
                          "again for this token")
                    _set_processing(metadata_file, **{REBUILD_FAILED_KEY: token})
                    self.rebuild_failed.append((bill, str(one)))

    def control_bills(self, bill: str):
        """Other bills of the failed bill's session to check the builder on, best first: the last one built this
        run, then those recorded under this run's token, then the rest in an order spread across the session (a
        hash of the name, so broken neighbours in folder order aren't tried together). Never one whose rebuild
        failed, this run or before, nor a control that failed this run."""
        st, sess, _ = BILL_RE.match(bill).groups()
        skip = {b for b, _ in self.rebuild_failed} | self.control_failed | {bill}
        last = self.last_built.get((st, sess))
        if last and last not in skip:
            yield last
            skip.add(last)
        token = self.token_for(self.workspace / bill / "metadata.json")
        folder = self.workspace / f"country:us/state:{st}/sessions/{sess}/bills"
        rest = []
        for d in sorted(folder.iterdir(), key=lambda d: hashlib.sha256(d.name.encode()).hexdigest()):
            b = f"country:us/state:{st}/sessions/{sess}/bills/{d.name}"
            if b in skip or not (d / "metadata.json").is_file():
                continue
            try:
                with open(d / "metadata.json", "r", encoding="utf-8") as f:
                    proc = json.load(f).get("_processing") or {}
            except (OSError, ValueError, AttributeError):  # a file that can't be read is no control
                continue
            if REBUILD_FAILED_KEY in proc:
                continue
            if token and str(proc.get(REBUILD_KEY) or "") == token:
                yield b
            else:
                rest.append(b)
        yield from rest

    def control_build(self, bill: str, why: str):
        """The builder failed on `bill` alone: build control bills (control_bills, up to CONTROL_TRIES) one at a
        time into a temporary folder, with nothing committed and no stamp written. Returns when one builds (the
        failure is the bill's); else extract stops, marking nothing."""
        tried = []
        for control in self.control_bills(bill):
            st, sess, name = BILL_RE.match(control).groups()
            print(f"   🔎 Checking the builder on {name} (a control build: nothing is committed)")
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "files"
                self.view.materialize(control, root)
                try:
                    self.build(Path(tmp), st, sess, [name], files_root=root, control=True)
                except BuildFailed as c:
                    self.control_failed.add(control)
                    tried.append(name)
                    if len(tried) >= CONTROL_TRIES:
                        raise StepFailed(
                            f"the substance builder failed on {bill} alone, and on {len(tried)} other bills of its "
                            f"session ({', '.join(tried)}) too: that's the builder or its settings, not the bills, so "
                            f"none is marked and the next run tries them again. The last error: {c}") from None
                    continue
            self.last_built[(st, sess)] = control  # it builds: the next failure's control, with no search
            return
        raise StepFailed(f"the substance builder failed on {bill} alone, and its session has no other bill that builds "
                         f"({', '.join(tried) or 'none to try'}), so it isn't marked and extract stops. The error: {why}")

    def _flush_touched(self):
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
            self.stamps.pop(bill, None)
            self.view.release(bill, self.scratch)
            st, sess, _ = BILL_RE.match(bill).groups()
            self.last_built[(st, sess)] = bill
        self.touched = []

    def _flush(self, groups):
        for bill in self.touched:
            stamp = self.stamps.get(bill)  # kept until the flush succeeds: a batch built again bill by bill needs it
            if stamp is not None:
                stamp()
            self.record_token(self.workspace / bill / "metadata.json")
        checks = []  # kept only once the batch is committed: a batch built again bill by bill isn't counted twice
        with tempfile.TemporaryDirectory() as out:
            for (st, sess), names in groups.items():
                checks += self.build(Path(out), st, sess, names)
            commit = self.view.commit(
                f"Extract: originals and texts for {len(self.touched)} bill(s)\n\n{self.made_by or ''}".rstrip() + "\n",
                readme=self.readme() if self.view.pending and not self.view.tip else None)
            self.counts["files_commits"] += commit is not None
            for (st, sess), names in groups.items():
                for name in names:
                    src = Path(out) / f"{st}-{sess}" / st / sess / name / "substance.jsonl"
                    shutil.copyfile(src, self.workspace / f"country:us/state:{st}/sessions/{sess}/bills/{name}" / "substance.jsonl")
            self.counts["substance_written"] += len(self.touched)
        self.flags += checks
        self.save_flags()

    def build(self, out: Path, st: str, sess: str, names: List[str], files_root: Optional[Path] = None,
              control: bool = False):
        bills = out / f"{st}-{sess}.bills"
        bills.write_text("".join(f"{n}\n" for n in names), encoding="utf-8")
        cmd = [BUILDER_PYTHON, "-I", str(SUBSTANCE / "build.py"), st, "--repo", str(self.workspace),
               "--out", str(out / f"{st}-{sess}"), "--session", sess, "--originals-on", "files",
               "--files-root", str(files_root or self.scratch), "--bills", str(bills), "--carry-over"]
        if self.made_by:
            cmd += ["--made-by", self.made_by]
        r = subprocess.run(cmd, capture_output=True, text=True)
        print(r.stdout.rstrip())
        if r.returncode < 0:  # killed: out of memory, or the run is being stopped. Never the bills' fault
            raise StepFailed(f"the substance builder was killed by signal {-r.returncode} for {st} {sess} "
                             f"({len(names)} bills): out of memory, or the run was stopped. Nothing of these bills "
                             "was committed, and none is marked")
        if r.returncode:
            raise BuildFailed(f"the substance builder failed for {st} {sess} ({len(names)} bills); nothing of these "
                             f"bills was committed: {r.stderr.strip()[-3000:]}")
        if control:  # a control build's bill isn't committed: its flags aren't this run's news
            return []
        try:
            checks = json.loads((out / f"{st}-{sess}" / f"{st}.checks.json").read_text(encoding="utf-8"))
            flags = checks.get("flags") or []
        except (OSError, ValueError, AttributeError) as e:
            print(f"::warning::substance {st} {sess}: the builder's checks.json didn't read ({type(e).__name__}), so its "
                  f"flags aren't kept")
            return []
        for f in flags:
            print(f"::warning::{workflow_escape(f'substance {st} {sess}: {f}')}")
        return [(st, sess, checks)]

    def save_flags(self, now: Optional[datetime.datetime] = None):
        """This run's committed builds' flags into FLAGS_FILE in the workspace (saved with main by save.sh), with the
        last FLAG_NIGHTS nights' entries, one per night, state, session and:
        - note no document rule matches (check.py's documents_no_rule, digits as '#'): {night (UTC date), state,
          session, documents_no_rule, count, bills, notes, examples}. count and bills are added up over the night's
          batches (a bill built again in a second run that night counts again); notes and examples, up to 5 each;
        - other flag kind (check.py's flag_kinds): {night, state, session, kind, flag, batches}: flag is the first
          batch's text, batches how many batches flagged it.
        Called after each batch and at the end of the run, so old nights go when nothing is built too. The file is
        removed when it would be empty."""
        now = now or datetime.datetime.now(datetime.timezone.utc)
        path = self.workspace / FLAGS_FILE
        try:
            entries = json.loads(path.read_text(encoding="utf-8")) if path.exists() else []
            if not isinstance(entries, list):
                raise ValueError("not a list")
        except (OSError, ValueError) as e:
            print(f"::warning::{FLAGS_FILE} didn't read ({e}); written again from this run's flags")
            entries = []
        night = now.strftime("%Y-%m-%d")
        oldest = (now - datetime.timedelta(days=FLAG_NIGHTS)).strftime("%Y-%m-%d")
        key = lambda e: (e.get("night"), e.get("state"), e.get("session"),
                         ("documents_no_rule", e["documents_no_rule"]) if "documents_no_rule" in e else e.get("kind"))
        kept = [e for e in entries if isinstance(e, dict) and str(e.get("night") or "") > oldest]
        before = json.dumps(entries)  # kept's entries are added to in place below
        at = {key(e): e for e in kept}
        for st, sess, checks in self.flags:
            for shape, n in (checks.get("documents_no_rule") or {}).items():
                e = {"night": night, "state": st, "session": sess, "documents_no_rule": shape}
                e = at.setdefault(key(e), {**e, "count": 0, "bills": 0, "notes": [], "examples": []})
                e["count"] += n.get("count", 0)
                e["bills"] += n.get("bills", 0)
                e["notes"] = (e["notes"] + [x for x in n.get("notes") or [] if x not in e["notes"]])[:5]
                e["examples"] = (e["examples"] + [x for x in n.get("first") or [] if x not in e["examples"]])[:5]
            flags = checks.get("flags") or []
            kinds = checks.get("flag_kinds") or [re.sub(r"\d+", "#", str(f)) for f in flags]
            for f, kind in zip(flags, kinds):
                if str(kind).startswith("documents_no_rule"):  # in the added-up entries above
                    continue
                e = {"night": night, "state": st, "session": sess, "kind": kind}
                at.setdefault(key(e), {**e, "flag": str(f), "batches": 0})["batches"] += 1
        self.flags = []
        kept = list(at.values())
        if json.dumps(kept) == before and path.exists():
            return
        if not kept:
            path.unlink(missing_ok=True)
            return
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(path.name + ".tmp")
        tmp.write_text(json.dumps(kept, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
        tmp.replace(path)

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
        self.save_flags()  # a run that built nothing still lets FLAGS_FILE's old nights go
