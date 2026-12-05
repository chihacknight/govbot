#!/usr/bin/env python3
"""Draw the one social preview image every page shares (docs/src/og.png, 1200x630).

    python3 scripts/build_og_image.py            # rewrite docs/src/og.png
    python3 scripts/build_og_image.py --check    # exit 1 if og.png is missing or the wrong size

It needs ImageMagick (`convert`) and an installed serif and sans font (Noto, DejaVu or Liberation).
The colours are the site's dark theme (--gb-bg, --gb-text, --gb-blue-hi in
docs/src/dashboard/assets/govbot.css); the picture is the site's own mark
(docs/src/dashboard/assets/govbot-mark.png, the Govbot robot mark that is the header logo on every page,
added by frankies2727 in #153 as the mark provided to them). Rebuild it when the
wording or the mark changes, and commit the PNG: the deploy only copies it.
"""
import argparse
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs/src/og.png"
MARK = ROOT / "docs/src/dashboard/assets/govbot-mark.png"
SIZE = (1200, 630)

NAME = "Govbot"
TAGLINE = ["Legislative data you can", "download and explore"]
FOOT = "getgovbot.org  ·  An open civic data project from ChiHackNight"

BG, BG2, TEXT, MUTED, BLUE = "#080B12", "#0F1A33", "#F4F5F7", "#A9B2C3", "#4C7DFF"

SERIF = ["/usr/share/fonts/truetype/noto/NotoSerif-Bold.ttf", "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
         "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"]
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
    serif, sans = font(SERIF), font(SANS)
    w, h = SIZE
    tmp = out.with_suffix(".mark.png")
    try:
        # The mark at 400 px with rounded corners (a white-on-black mask copied into its alpha).
        subprocess.run([convert, str(MARK), "-resize", "400x400", "-alpha", "off",
                        "(", "-size", "400x400", "xc:black", "-fill", "white", "-draw", "roundrectangle 0,0 399,399 44,44", ")",
                        "-compose", "CopyOpacity", "-composite", str(tmp)], check=True)
        cmd = [convert,
               # Dark background with a soft blue glow, flattened so nothing is transparent.
               "-size", f"{w}x{h}", f"radial-gradient:{BG2}-{BG}", "-alpha", "off", "-gravity", "NorthWest",
               str(tmp), "-geometry", "+90+115", "-composite",
               # A thin blue rule, the name, the tagline, the footer.
               "-fill", BLUE, "-draw", "rectangle 560,140 640,148",
               "-font", serif, "-fill", TEXT, "-pointsize", "112", "-annotate", "+560+160", NAME,
               "-font", sans, "-fill", TEXT, "-pointsize", "46", "-annotate", "+560+330", "\n".join(TAGLINE),
               "-font", sans, "-fill", MUTED, "-pointsize", "26", "-annotate", "+560+500", "An open civic data project\nfrom ChiHackNight",
               "-gravity", "SouthWest", "-font", sans, "-fill", MUTED, "-pointsize", "24", "-annotate", "+90+36", FOOT.split("  ·  ")[0],
               "-strip", "-colors", "256", "-define", "png:compression-level=9", f"PNG8:{out}"]
        subprocess.run(cmd, check=True)
    finally:
        tmp.unlink(missing_ok=True)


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
