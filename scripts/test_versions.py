"""Tests for versions.py: python3 -m pytest scripts/test_versions.py (copies the real manifests)."""
import importlib.util
import json
import shutil
import stat
import zipfile
from pathlib import Path

import pytest

spec = importlib.util.spec_from_file_location("versions", Path(__file__).with_name("versions.py"))
versions = importlib.util.module_from_spec(spec)
spec.loader.exec_module(versions)

REAL = Path(__file__).resolve().parent.parent


@pytest.fixture
def repo(tmp_path):
    """A copy of the repo's version files, so a test can break them."""
    shutil.copy(REAL / "VERSION", tmp_path / "VERSION")
    for path, *_ in versions.MANIFESTS + versions.LOCKS:
        (tmp_path / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy(REAL / path, tmp_path / path)
    return tmp_path


def test_the_repo_agrees_with_itself():
    assert versions.check(REAL) == []


def test_set_stamps_every_manifest_and_lock_and_touches_nothing_else(repo):
    before = {p: (repo / p).read_text() for p, *_ in versions.MANIFESTS + versions.LOCKS}
    major_minor = versions.read_major_minor(repo)
    target = f"{major_minor}.7919"
    versions.set_version(repo, target)
    assert versions.check(repo, exact=target) == []
    for path, text in before.items():
        after = (repo / path).read_text()
        assert after != text, f"{path} was not changed"
        # Only version values differ: put the old ones back and the file is as it was.
        assert after.replace(target, f"{major_minor}.0") == text, path


def test_a_manifest_in_another_major_minor_is_drift(repo):
    versions.set_manifest(repo, "actions/mcp/package.json", "json", "0.9.0")
    problems = versions.check(repo)
    assert any("actions/mcp/package.json" in p and "VERSION" in p for p in problems), problems


def test_a_lock_file_that_disagrees_with_its_manifest_is_drift(repo):
    versions.set_lock(repo, "actions/govbot/Cargo.lock", "cargo", "govbot", f"{versions.read_major_minor(repo)}.7")
    problems = versions.check(repo)
    assert any("Cargo.lock" in p and "Cargo.toml" in p for p in problems), problems


def test_exact_catches_a_release_that_missed_one_file(repo):
    target = f"{versions.read_major_minor(repo)}.5"
    versions.set_version(repo, target)
    versions.set_manifest(repo, "apps/desktop/package.json", "json", f"{versions.read_major_minor(repo)}.4")
    problems = versions.check(repo, exact=target)
    assert any("apps/desktop/package.json" in p and "expected" in p for p in problems), problems


def test_set_refuses_another_major_minor_and_junk(repo):
    with pytest.raises(SystemExit):
        versions.set_version(repo, "9.9.1")
    with pytest.raises(SystemExit):
        versions.set_version(repo, "1.2")


def test_a_broken_version_file_is_an_error(repo):
    (repo / "VERSION").write_text("0.2.0\n")
    with pytest.raises(SystemExit):
        versions.check(repo)


def test_cli_and_mcpb_are_compared_with_the_release_version(repo, tmp_path):
    target = f"{versions.read_major_minor(repo)}.3"
    fake = tmp_path / "govbot"
    fake.write_text(f"#!/bin/sh\necho 'govbot {target} (abc1234, 2026-12-05)'\n")
    fake.chmod(fake.stat().st_mode | stat.S_IEXEC)
    bundle = tmp_path / "govbot.mcpb"
    with zipfile.ZipFile(bundle, "w") as z:
        z.writestr("manifest.json", json.dumps({"version": target}))
    versions.set_version(repo, target)
    assert versions.check(repo, exact=target, cli=str(fake), mcpb=str(bundle)) == []

    fake.write_text("#!/bin/sh\necho 'govbot 0.0.1'\n")
    with zipfile.ZipFile(bundle, "w") as z:
        z.writestr("manifest.json", json.dumps({"version": "0.0.1"}))
    problems = versions.check(repo, exact=target, cli=str(fake), mcpb=str(bundle))
    assert len(problems) == 2, problems


def test_the_cli_version_must_equal_the_release_not_just_start_with_it(repo, tmp_path):
    target = f"{versions.read_major_minor(repo)}.1"
    versions.set_version(repo, target)
    fake = tmp_path / "govbot"
    fake.chmod(0o755) if fake.exists() else None
    for said in (f"{target}9 (abc1234, 2026-12-05)", f"{target}+dev"):
        fake.write_text(f"#!/bin/sh\necho 'govbot {said}'\n")
        fake.chmod(0o755)
        assert len(versions.check(repo, exact=target, cli=str(fake))) == 1, said
