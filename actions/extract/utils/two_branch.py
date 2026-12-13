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

Every CHECKPOINT_SECONDS (the old background loop's 30 minutes) the flush is followed by scripts/save.sh, which
pushes `files` before main and main only if `files` went through. The action's last step runs save.sh once more.
"""
import collections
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
UNBUILT = "extract-unbuilt.txt"  # in the view's folder: the metadata.json files a flush has stamped, until it ends
BILL_RE = re.compile(r"^country:us/state:([^/]+)/sessions/([^/]+)/bills/([^/]+)$")


class StepFailed(Exception):
    """The builder or a save failed: extract stops, and what was flushed before stays committed."""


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

    def rel(self, metadata_file: Path) -> str:
        bill = Path(metadata_file).parent.resolve().relative_to(self.workspace).as_posix()
        if not BILL_RE.match(bill):
            raise Refused(f"{bill} isn't a bill folder (country:us/state:<st>/sessions/<session>/bills/<bill>)")
        return bill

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
        self.touched = []

    def _flush(self, groups):
        for bill in self.touched:
            stamp = self.stamps.pop(bill, None)
            if stamp is not None:
                stamp()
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
