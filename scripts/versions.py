#!/usr/bin/env python3
"""One version for the govbot CLI, Govbot Desktop and the MCP bundle.

`VERSION` (repo root) holds MAJOR.MINOR. Every manifest below carries MAJOR.MINOR.PATCH: in the
repo the patch is 0; a release build stamps the real patch (the CI counter) into them with
`set`, then proves they all agree with `check --exact`.

    python3 scripts/versions.py check                       # MAJOR.MINOR agrees everywhere (every PR)
    python3 scripts/versions.py set 0.1.19                  # stamp a release version into the checkout
    python3 scripts/versions.py check --exact 0.1.19 [--cli path/to/govbot] [--mcpb path/to/govbot.mcpb]
                                                            # the release job, after building

The edits are in place and textual (the files keep their layout); every file is read back
afterwards, so a change that did not take is an error, not a silent drift.
"""
import argparse
import json
import re
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# (path, kind). `toml` = the [package] version, `json` = the first top-level "version" key.
MANIFESTS = [
    ("actions/govbot/Cargo.toml", "toml"),
    ("apps/desktop/src-tauri/Cargo.toml", "toml"),
    ("apps/desktop/src-tauri/tauri.conf.json", "json"),
    ("apps/desktop/package.json", "json"),
    ("actions/mcp/package.json", "json"),
    ("actions/mcp/mcpb/manifest.json", "json"),
]
# (path, kind, package name). Lock files repeat their manifest's version.
LOCKS = [
    ("actions/govbot/Cargo.lock", "cargo", "govbot"),
    ("apps/desktop/src-tauri/Cargo.lock", "cargo", "govbot-desktop"),
    ("apps/desktop/package-lock.json", "npm", None),
    ("actions/mcp/package-lock.json", "npm", None),
]

SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)$")
MAJOR_MINOR = re.compile(r"^(\d+)\.(\d+)$")
JSON_VERSION = re.compile(r'("version"\s*:\s*")([^"]*)(")')
TOML_VERSION = re.compile(r'(?m)^(version\s*=\s*")([^"]*)(")')


def read_major_minor(root: Path) -> str:
    text = (root / "VERSION").read_text(encoding="utf-8").strip()
    if not MAJOR_MINOR.match(text):
        raise SystemExit(f"VERSION must be MAJOR.MINOR (like 0.2), found {text!r}")
    return text


def _toml_span(text: str):
    """The (start, end) of the version value inside the [package] table."""
    head = re.search(r"(?m)^\[package\]\s*$", text)
    if not head:
        raise ValueError("no [package] table")
    nxt = re.search(r"(?m)^\[", text[head.end():])
    end = head.end() + nxt.start() if nxt else len(text)
    m = TOML_VERSION.search(text, head.end(), end)
    if not m:
        raise ValueError("no version in [package]")
    return m.start(2), m.end(2)


def get_manifest(root: Path, path: str, kind: str) -> str:
    text = (root / path).read_text(encoding="utf-8")
    if kind == "toml":
        a, b = _toml_span(text)
        return text[a:b]
    version = json.loads(text).get("version")
    if not isinstance(version, str):
        raise ValueError("no top-level version")
    return version


def _put_json(text: str, old: str, new: str, count: int) -> str:
    """Replace the first `count` "version" values, which must all be `old`."""
    matches = list(JSON_VERSION.finditer(text))[:count]
    if len(matches) < count or any(m.group(2) != old for m in matches):
        raise ValueError(f"expected {count} version value(s) of {old}")
    for m in reversed(matches):
        text = text[: m.start(2)] + new + text[m.end(2):]
    return text


def set_manifest(root: Path, path: str, kind: str, new: str) -> None:
    file = root / path
    text = file.read_text(encoding="utf-8")
    old = get_manifest(root, path, kind)
    if kind == "toml":
        a, b = _toml_span(text)
        text = text[:a] + new + text[b:]
    else:
        text = _put_json(text, old, new, 1)
    file.write_text(text, encoding="utf-8", newline="")


def get_lock(root: Path, path: str, kind: str, name) -> str:
    text = (root / path).read_text(encoding="utf-8")
    if kind == "cargo":
        m = re.search(r'(?m)^name = "%s"\nversion = "([^"]*)"' % re.escape(name), text)
        if not m:
            raise ValueError(f"no package {name}")
        return m.group(1)
    data = json.loads(text)
    top, inner = data.get("version"), data.get("packages", {}).get("", {}).get("version")
    if top != inner:
        raise ValueError(f"top-level version {top} and packages[''] version {inner} differ")
    return top


def set_lock(root: Path, path: str, kind: str, name, new: str) -> None:
    file = root / path
    old = get_lock(root, path, kind, name)
    text = file.read_text(encoding="utf-8")
    if kind == "cargo":
        pattern = re.compile(r'(?m)^(name = "%s"\nversion = ")([^"]*)(")' % re.escape(name))
        text = pattern.sub(lambda m: m.group(1) + new + m.group(3), text, count=1)
    else:
        text = _put_json(text, old, new, 2)  # the file's own, then packages[""]
    file.write_text(text, encoding="utf-8", newline="")


def set_version(root: Path, version: str) -> None:
    m = SEMVER.match(version)
    if not m:
        raise SystemExit(f"{version!r} is not MAJOR.MINOR.PATCH")
    want = read_major_minor(root)
    if f"{m.group(1)}.{m.group(2)}" != want:
        raise SystemExit(f"{version} is not in VERSION's {want}. Change VERSION first for a new MAJOR.MINOR.")
    for path, kind in MANIFESTS:
        set_manifest(root, path, kind, version)
    for path, kind, name in LOCKS:
        set_lock(root, path, kind, name, version)
    problems = check(root, exact=version)
    if problems:
        raise SystemExit("version stamp did not take:\n  " + "\n  ".join(problems))


def check(root: Path, exact=None, cli=None, mcpb=None) -> list:
    """Everything that disagrees, as sentences. Empty when all is well."""
    problems = []
    major_minor = read_major_minor(root)
    manifest_versions = {}
    for path, kind in MANIFESTS:
        try:
            version = get_manifest(root, path, kind)
        except (OSError, ValueError) as error:
            problems.append(f"{path}: {error}")
            continue
        manifest_versions[path] = version
        m = SEMVER.match(version)
        if not m:
            problems.append(f"{path}: {version!r} is not MAJOR.MINOR.PATCH")
        elif f"{m.group(1)}.{m.group(2)}" != major_minor:
            problems.append(f"{path}: {version} is not in VERSION's {major_minor}")
        if exact and version != exact:
            problems.append(f"{path}: {version}, expected {exact}")
    manifest_for_lock = {
        "actions/govbot/Cargo.lock": "actions/govbot/Cargo.toml",
        "apps/desktop/src-tauri/Cargo.lock": "apps/desktop/src-tauri/Cargo.toml",
        "apps/desktop/package-lock.json": "apps/desktop/package.json",
        "actions/mcp/package-lock.json": "actions/mcp/package.json",
    }
    for path, kind, name in LOCKS:
        try:
            version = get_lock(root, path, kind, name)
        except (OSError, ValueError) as error:
            problems.append(f"{path}: {error}")
            continue
        expected = manifest_versions.get(manifest_for_lock[path])
        if expected and version != expected:
            problems.append(f"{path}: {version}, but {manifest_for_lock[path]} says {expected}")
    if cli:
        if not exact:
            problems.append("--cli needs --exact")
        else:
            try:
                out = subprocess.run([cli, "--version"], capture_output=True, text=True, timeout=30).stdout.strip()
            except (OSError, subprocess.SubprocessError) as error:
                out = f"(could not run: {error})"
            words = out.split()
            if len(words) < 2 or words[0] != "govbot" or words[1] != exact:
                problems.append(f"{cli} --version says {out!r}, expected 'govbot {exact}' (then optionally the commit)")
    if mcpb and not exact:
        problems.append("--mcpb needs --exact")
    elif mcpb:
        try:
            with zipfile.ZipFile(mcpb) as z:
                got = json.loads(z.read("manifest.json")).get("version")
        except (OSError, KeyError, ValueError, zipfile.BadZipFile) as error:
            got = f"(could not read: {error})"
        if exact and got != exact:
            problems.append(f"{mcpb} manifest.json says {got!r}, expected {exact}")
    return problems


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    sub = parser.add_subparsers(dest="cmd", required=True)
    check_p = sub.add_parser("check", help="fail when versions drift apart")
    check_p.add_argument("--exact", help="every version must be exactly this (a release build)")
    check_p.add_argument("--cli", help="a built govbot whose --version must match --exact")
    check_p.add_argument("--mcpb", help="a built govbot.mcpb whose manifest version must match --exact")
    set_p = sub.add_parser("set", help="stamp MAJOR.MINOR.PATCH into every manifest and lock file")
    set_p.add_argument("version")
    args = parser.parse_args(argv)
    if args.cmd == "set":
        set_version(args.root, args.version)
        print(f"Stamped {args.version}")
        return 0
    problems = check(args.root, exact=args.exact, cli=args.cli, mcpb=args.mcpb)
    for problem in problems:
        print(f"version drift: {problem}", file=sys.stderr)
    if not problems:
        print(f"Versions agree ({read_major_minor(args.root)}" + (f", exactly {args.exact}" if args.exact else "") + ")")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
