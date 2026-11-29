#!/usr/bin/env python3
"""Write the latest.json that installed Govbot Desktop apps check for updates.

Usage: latest-json.py <version> <dist-dir>  > latest.json

<dist-dir> holds the release files under their fixed names, each update file next to
its `.sig` (written by `tauri build` with createUpdaterArtifacts). Every platform whose
file and signature are both there is listed; the URLs point at this release's files via
releases/latest/download/, the same place the app reads latest.json from. Fails when no
platform is signed, so a release can't ship without updates.
"""
import json
import sys
from datetime import datetime, timezone
from pathlib import Path

BASE = "https://github.com/chihacknight/govbot/releases/latest/download/"

# Tauri updater platform key -> the release file that updates it.
PLATFORMS = {
    "darwin-aarch64": "Govbot-mac-arm64.app.tar.gz",
    "darwin-x86_64": "Govbot-mac-x64.app.tar.gz",
    "windows-x86_64": "Govbot-windows-x64-setup.exe",
    "linux-x86_64": "Govbot-linux-x64.AppImage",
    # A .deb install looks for its own key first, then falls back to the AppImage one.
    "linux-x86_64-deb": "Govbot-linux-x64.deb",
}


def latest_json(version: str, dist: Path, now: datetime) -> dict:
    platforms = {}
    for key, name in PLATFORMS.items():
        sig = dist / f"{name}.sig"
        if (dist / name).is_file() and sig.is_file():
            platforms[key] = {"signature": sig.read_text().strip(), "url": BASE + name}
    if not platforms:
        raise SystemExit("no signed update files in " + str(dist))
    return {
        "version": version,
        "notes": f"Govbot Desktop {version}",
        "pub_date": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": platforms,
    }


if __name__ == "__main__":
    version, dist = sys.argv[1], Path(sys.argv[2])
    print(json.dumps(latest_json(version, dist, datetime.now(timezone.utc)), indent=2))
