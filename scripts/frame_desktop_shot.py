#!/usr/bin/env python3
"""Frame a Govbot Desktop screenshot (1040x760 PNG) as the Mac window on the blue backdrop the home page uses.

    python3 scripts/frame_desktop_shot.py SHOT.png light|dark   # writes docs/src/dashboard/assets/desktop/app-mp-<theme>.webp

The backdrop and window size come from the existing app-mac-<theme>.webp (1488x1152, window at 120,120, 1248x912),
so the new picture sits in the same frame. The shot is scaled 1.2x into the window; a 36 px title bar with the three
Mac buttons is added above it (the shots have no window chrome). Needs ImageMagick (convert).
"""
import shutil
import subprocess
import sys
from pathlib import Path

DESK = Path(__file__).resolve().parent.parent / "docs/src/dashboard/assets/desktop"
BAR = 36
R = 24


def main(argv):
    if len(argv) != 3 or argv[2] not in ("light", "dark"):
        print(__doc__)
        return 2
    shot, theme = Path(argv[1]), argv[2]
    convert = shutil.which("magick") or shutil.which("convert")
    if not convert or not shot.exists():
        print("need ImageMagick and an existing shot", file=sys.stderr)
        return 1
    base, out = DESK / f"app-mac-{theme}.webp", DESK / f"app-mp-{theme}.webp"
    top = subprocess.run([convert, str(shot), "-format", "%[pixel:p{3,3}]", "info:"], capture_output=True, text=True, check=True).stdout
    x, y, w, h = 120, 120 - BAR, 1248, 912 + BAR
    dots = []
    for i, c in enumerate(("#ff5f57", "#febc2e", "#28c840")):
        dots += ["-fill", c, "-draw", f"circle {x + 32 + i * 25},{y + BAR // 2} {x + 39 + i * 25},{y + BAR // 2}"]
    cmd = [convert, str(base),
           "(", "-size", f"{w}x{h}", f"xc:{top}", "(", str(shot), "-resize", "1248x912!", ")", "-geometry", f"+0+{BAR}", "-composite",
           "(", "-size", f"{w}x{h}", "xc:black", "-fill", "white", "-draw", f"roundrectangle 0,0 {w - 1},{h - 1} {R},{R}", ")",
           "-alpha", "off", "-compose", "CopyOpacity", "-composite", ")",
           "-geometry", f"+{x}+{y}", "-compose", "over", "-composite", *dots, "-quality", "88", "-define", "webp:method=6", str(out)]
    subprocess.run(cmd, check=True)
    print(f"wrote {out} ({out.stat().st_size} bytes)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
