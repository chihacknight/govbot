#!/usr/bin/env python3
"""Draw the one social preview image every page shares (docs/src/og.png, 1200x630).

    python3 scripts/build_og_image.py            # rewrite docs/src/og.png
    python3 scripts/build_og_image.py --check    # exit 1 if og.png is missing or the wrong size

It needs ImageMagick (`convert`) and an installed serif and sans font (Noto, DejaVu or Liberation).
The colours are the site's dark theme (--gb-bg, --gb-text, --gb-blue-hi in
docs/src/dashboard/assets/govbot.css); the picture is Erin Grumieaux's hand-drawn Govbot (the
Chicago-star cap robot, cut out by scripts/build_govbot_art.py). Rebuild it when the wording or the
art changes, and commit the PNG: the deploy only copies it.
"""
import argparse
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/src/og.png"
ART = ROOT / "docs/src/dashboard/assets/govbot/govbot-chicago.webp"
SIZE = (1200, 630)

NAME = "Govbot"
TITLE = ["Audit your", "Government"]
VALUES = "Data You Can Trust  ·  P2P Citizen Powered  ·  Ethical AI"
FOOT = "getgovbot.org  ·  An open civic data project from ChiHackNight"

BG, BG2, TEXT, MUTED, BLUE = "#080B12", "#0F1A33", "#F4F5F7", "#A9B2C3", "#4C7DFF"
BLUE_HI = "#8FB0FF"

SERIF = ["/usr/share/fonts/truetype/noto/NotoSerif-Bold.ttf", "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
         "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"]
SANS_BOLD = ["/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf", "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
             "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]
SANS = ["/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]


def font(paths):
    for p in paths:
        if Path(p).exists():
            return p
    raise SystemExit("no usable font found: install Noto, Liberation or DejaVu fonts")


def build(out: Path = OUT) -> None:
    convert = shutil.which("magick") or shutil.which("convert")
    if not convert:
        raise SystemExit("ImageMagick (convert) is needed")
    serif, sans, sans_bold = font(SERIF), font(SANS), font(SANS_BOLD)
    w, h = SIZE
    cmd = [convert,
           # Dark background with a soft blue glow, flattened so nothing is transparent.
           "-size", f"{w}x{h}", f"radial-gradient:{BG2}-{BG}", "-alpha", "off", "-gravity", "NorthWest",
           # Left: Erin's Govbot with the name under it. Right: the slogan, the values, the address.
           "(", str(ART), "-resize", "x400", ")", "-geometry", "+125+40", "-composite",
           "-font", serif, "-fill", TEXT, "-pointsize", "72", "-annotate", "+150+460", NAME,
           "-fill", BLUE, "-draw", "rectangle 600,140 680,147",
           "-font", serif, "-fill", TEXT, "-pointsize", "80", "-annotate", "+596+160", "\n".join(TITLE),
           "-font", sans, "-fill", MUTED, "-pointsize", "21", "-annotate", "+600+390", VALUES,
           "-font", sans_bold, "-fill", BLUE_HI, "-pointsize", "44", "-annotate", "+600+470", "getgovbot.org",
           "-strip", "-colors", "256", "-define", "png:compression-level=9", f"PNG8:{out}"]
    subprocess.run(cmd, check=True)


def check(path: Path = OUT) -> int:
    data = path.read_bytes() if path.exists() else b""
    if data[:8] != b"\x89PNG\r\n\x1a\n" or int.from_bytes(data[16:20], "big") != SIZE[0] or int.from_bytes(data[20:24], "big") != SIZE[1]:
        print(f"{path}: missing or not a {SIZE[0]}x{SIZE[1]} PNG", file=sys.stderr)
        return 1
    if len(data) > 300_000:
        print(f"{path}: {len(data)} bytes, over the 300 KB budget", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    if a.check:
        sys.exit(check())
    build()
    print(f"wrote {OUT} ({OUT.stat().st_size} bytes)")
