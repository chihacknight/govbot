"""Offline test for latest-json.py: python3 apps/desktop/scripts/test_latest_json.py"""
import importlib.util
import tempfile
from datetime import datetime, timezone
from pathlib import Path

spec = importlib.util.spec_from_file_location("latest_json", Path(__file__).with_name("latest-json.py"))
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)

with tempfile.TemporaryDirectory() as d:
    dist = Path(d)
    for name in ["Govbot-mac-arm64.app.tar.gz", "Govbot-windows-x64-setup.exe", "Govbot-linux-x64.AppImage"]:
        (dist / name).write_text("x")
        (dist / f"{name}.sig").write_text("SIG-" + name + "\n")
    (dist / "Govbot-linux-x64.deb").write_text("x")  # no .sig: left out
    (dist / "Govbot-mac-arm64.dmg").write_text("x")  # installers aren't update files
    out = mod.latest_json("0.2.0", dist, datetime(2026, 12, 1, tzinfo=timezone.utc))
    assert out["version"] == "0.2.0" and out["pub_date"] == "2026-12-01T00:00:00Z"
    assert set(out["platforms"]) == {"darwin-aarch64", "windows-x86_64", "linux-x86_64"}, out["platforms"]
    assert out["platforms"]["darwin-aarch64"] == {
        "signature": "SIG-Govbot-mac-arm64.app.tar.gz",
        "url": "https://github.com/chihacknight/govbot/releases/download/desktop-v0.2.0/Govbot-mac-arm64.app.tar.gz",
    }

with tempfile.TemporaryDirectory() as d:
    try:
        mod.latest_json("0.2.0", Path(d), datetime.now(timezone.utc))
        raise AssertionError("an unsigned release must fail")
    except SystemExit:
        pass

print("ok")
