#!/usr/bin/env python3
"""Cut Erin Grumieaux's three hand-drawn Govbots out of the paper they were scanned on.

    python3 scripts/build_govbot_art.py            # rewrite the cut-outs and the header crop
    python3 scripts/build_govbot_art.py --check    # exit 1 if any output is missing

Source (kept in the repo): docs/src/dashboard/assets/govbot/source/erin-grumieaux-govbot-3up.jpg
Outputs, in docs/src/dashboard/assets/govbot/:
    govbot-uncle-sam.png / .webp, govbot-chicago.png / .webp, govbot-beanie.png / .webp
        transparent cut-outs, full robot with pencil shadow and Erin's "EG" signature (.webp is 2x of the .png)
    govbot-body.webp (300 px tall) / .png (400 px tall)
        the Chicago-star cap robot alone, full body, trimmed tight, no signature: the site logo (header, footer, hub, feed avatar)
    govbot-head-32.png (favicon), govbot-touch-180.png (touch icon: the full body on white)
    apps/desktop/assets/govbot-icon.png
        Govbot Desktop's app icon source: the Chicago robot alone on transparency, filling a 1024 square
        square crop of the Chicago-star cap robot's head and hat, for the favicon and touch icon only (a full body is illegible at 32 px)

How the paper becomes transparent: each robot's ink outline is closed, so everything inside it
(the white body, the screen) is kept fully opaque. Outside the outline, white paper becomes
transparent in proportion to how white it is ("colour to alpha"), so the pencil shadow and the
signature keep their grain, edges stay soft, and no white halo is left on a dark background.

Needs numpy, scipy and Pillow (pip install numpy scipy pillow); not part of the deploy, the PNG/WebP
files are committed.
"""
import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ART = ROOT / "docs/src/dashboard/assets/govbot"
SOURCE = ART / "source/erin-grumieaux-govbot-3up.jpg"
# name, left and right edge (in source pixels) of each robot, with its shadow and signature
ROBOTS = [("govbot-uncle-sam", 150, 740), ("govbot-chicago", 740, 1335), ("govbot-beanie", 1335, 1960)]
HEAD = "govbot-head"          # favicon only
TOUCH = "govbot-touch-180"    # apple-touch-icon: iOS paints transparency black, so the body sits on white
HEAD_BOX = (835, 395, 1175, 735)  # head and hat of the Chicago robot in the source: a square
INK = 205        # darker than this is outline; everything enclosed by outline is the robot
PAPER = 246      # lighter than this is paper
PAD = 14
BODY = "govbot-body"          # the Chicago robot alone, trimmed tight, with its shadow and the EG signature (light halo for dark pages): the site logo
SIGNATURE = (1140, 945, 1235, 1015)  # where Erin signed the Chicago drawing, in source pixels
BODY_HEIGHT = (300, 400)    # .webp is for the pages (header, footer, hub, feed), .png is for outside sites
FOOT_GROW = 5    # a foot's blob grows by this much to reach its outline
SHADOW_Y = 945   # source row below which small gaps are shadow grain, not robot
APP_ICON = ROOT / "apps/desktop/assets/govbot-icon.png"  # Govbot Desktop's icon source (`npx tauri icon`)


def hull(mask):
    """The solid convex hull of a blob (a small boolean picture), as a boolean picture of the same size."""
    import numpy as np
    from PIL import Image, ImageDraw
    from scipy.spatial import ConvexHull
    pts = np.argwhere(mask)
    poly = [(int(x), int(y)) for y, x in pts[ConvexHull(pts).vertices]]
    im = Image.new("L", (mask.shape[1], mask.shape[0]), 0)
    ImageDraw.Draw(im).polygon(poly, fill=255)
    return np.asarray(im) > 0


def cut_out(rgb, with_body=False):
    import numpy as np
    from scipy import ndimage as ndi
    a = np.asarray(rgb, dtype=np.float32)
    lum = a.min(axis=2)
    ink = ndi.binary_closing(lum < INK, iterations=2)
    # What the outline encloses is the robot. Tiny gaps in the dense pencil grain of the shadow and in
    # the signature are not: they stay paper, so they turn transparent like the rest of the paper.
    filled = ndi.binary_fill_holes(ink)
    holes, n = ndi.label(filled & ~ink)
    area = ndi.sum(np.ones_like(lum), holes, index=np.arange(1, n + 1))
    keep = np.zeros(n + 1, bool)
    ys = ndi.center_of_mass(np.ones_like(lum), holes, index=np.arange(1, n + 1))
    for i, size in enumerate(area, 1):
        # below the feet line (SHADOW_Y) only the feet themselves are robot; the rest is grain and signature
        keep[i] = size > 400 or ys[i - 1][0] < SHADOW_Y
    rows = np.arange(lum.shape[0])[:, None] < SHADOW_Y
    # The feet are open at the bottom (the shadow starts there), so find each as a paper-white blob
    # too big to be grain and not flat like the paper between them, and fill its convex hull.
    disc = np.hypot(*np.ogrid[-5:6, -5:6]) <= 5
    light = ndi.binary_opening((lum >= 215) & ~rows, structure=disc)
    blobs, m = ndi.label(light)
    feet = np.zeros(lum.shape, bool)
    for i, sl in enumerate(ndi.find_objects(blobs), 1):
        sl = (slice(max(sl[0].start - 10, 0), sl[0].stop + 10), slice(max(sl[1].start - 10, 0), sl[1].stop + 10))
        h, w = sl[0].stop - sl[0].start - 20, sl[1].stop - sl[1].start - 20
        if 300 < (blobs[sl] == i).sum() < 4000 and h >= 30 and w <= 75:
            feet[sl] |= hull(ndi.binary_dilation(blobs[sl] == i, iterations=FOOT_GROW))
    body = feet
    body = body | (rows & (ink | (lum < INK))) | keep[holes]
    # colour to alpha, with the paper level lifted to pure white so JPEG noise leaves no haze
    alpha = np.clip((255.0 - a - (255 - PAPER)) / PAPER, 0, 1).max(axis=2)
    alpha = np.where(alpha < 0.04, 0, alpha)
    body_soft = ndi.gaussian_filter(body.astype(np.float32), 0.7)
    alpha = np.maximum(alpha, np.where(body, 1.0, body_soft * (lum < 252)))
    safe = np.maximum(alpha, 1e-3)[..., None]
    colour = 255.0 - (255.0 - a) / safe
    colour = np.where((alpha > 0.999)[..., None], a, colour)
    out = np.dstack([np.clip(colour, 0, 255), alpha * 255.0]).round().astype(np.uint8)
    return (out, body) if with_body else out


def app_icon(rgb, size=1024, fill=0.94):
    """Govbot Desktop's app icon: the Chicago robot alone on transparency (no paper, no pencil
    shadow, no signature), as large as the square allows. `npx tauri icon` makes every size from it."""
    import numpy as np
    from PIL import Image
    from scipy import ndimage as ndi
    out, body = cut_out(rgb, with_body=True)
    above_feet = np.arange(out.shape[0])[:, None] < SHADOW_Y
    keep = above_feet | ndi.binary_dilation(body, iterations=2)
    out[..., 3] = np.where(keep, out[..., 3], 0)
    robot = Image.fromarray(out, "RGBA").crop((740, 0, 1335, out.shape[0]))
    sig = (SIGNATURE[0] - 740, SIGNATURE[1], SIGNATURE[2] - 740, SIGNATURE[3])
    robot.paste((0, 0, 0, 0), sig)
    robot = robot.crop(robot.getchannel("A").point(lambda v: 255 if v > 30 else 0).getbbox())
    scale = size * fill / max(robot.size)
    robot = robot.resize((round(robot.width * scale), round(robot.height * scale)), Image.LANCZOS)
    icon = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    icon.alpha_composite(robot, ((size - robot.width) // 2, (size - robot.height) // 2))
    return icon


def main(argv=None):
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args(argv)
    names = [r[0] for r in ROBOTS] + [BODY]
    extra = [HEAD + "-32.png", TOUCH + ".png"]
    if args.check:
        bad = [f"{n}.{e}" for n in names for e in ("png", "webp") if not (ART / f"{n}.{e}").exists()]
        bad += [e for e in extra if not (ART / e).exists()]
        if not SOURCE.exists():
            bad.append(str(SOURCE.relative_to(ROOT)))
        print("missing: " + ", ".join(bad) if bad else "ok")
        return 1 if bad else 0
    from PIL import Image
    rgb = Image.open(SOURCE).convert("RGB")
    rgba = Image.fromarray(cut_out(rgb), "RGBA")
    for name, x0, x1 in ROBOTS:
        piece = rgba.crop((x0, 0, x1, rgba.height))
        box = piece.getchannel("A").point(lambda v: 255 if v > 30 else 0).getbbox()
        l, t, r, b = box
        piece = piece.crop((max(l - PAD, 0), max(t - PAD, 0), min(r + PAD, piece.width), min(b + PAD, piece.height)))
        # the .png is half size (a page shows it at most ~400 px wide); the .webp keeps the 2x pixels
        piece.save(ART / f"{name}.webp", quality=88, method=6)
        piece.resize((piece.width // 2, piece.height // 2), Image.LANCZOS).save(ART / f"{name}.png", optimize=True)
        print(name, piece.size)
    # The full-body logo: the Chicago robot with its shadow and Erin's "EG" signature, trimmed to its own edges.
    # The signature is black pencil and would vanish on a dark page, so it gets a soft light halo under it
    # (invisible on a light page).
    from PIL import ImageFilter
    sig = rgba.crop(SIGNATURE)
    ink = sig.getchannel("A").point(lambda v: 255 if v > 40 else 0).filter(ImageFilter.MaxFilter(9)).filter(ImageFilter.GaussianBlur(3))
    halo = Image.new("RGBA", sig.size, (255, 255, 255, 0))
    halo.putalpha(ink.point(lambda v: min(255, v * 2)))
    layer = Image.new("RGBA", rgba.size, (0, 0, 0, 0))
    layer.paste(halo, SIGNATURE[:2])
    haloed = Image.alpha_composite(layer, rgba)
    body = haloed.crop((740, 0, 1335, haloed.height))
    l, t, r, b = body.getchannel("A").point(lambda v: 255 if v > 30 else 0).getbbox()
    body = body.crop((max(l - 6, 0), max(t - 6, 0), min(r + 6, body.width), min(b + 6, body.height)))
    for height, ext, opts in ((BODY_HEIGHT[0], "webp", {"quality": 90, "method": 6}), (BODY_HEIGHT[1], "png", {"optimize": True})):
        body.resize((round(body.width * height / body.height), height), Image.LANCZOS).save(ART / f"{BODY}.{ext}", **opts)
    head = rgba.crop(HEAD_BOX)
    head.resize((32, 32), Image.LANCZOS).save(ART / f"{HEAD}-32.png", optimize=True)
    pad = 14
    h = 180 - 2 * pad
    small = body.resize((round(body.width * h / body.height), h), Image.LANCZOS)
    icon = Image.new("RGBA", (180, 180), (255, 255, 255, 255))
    icon.alpha_composite(small, ((180 - small.width) // 2, pad))
    icon.convert("RGB").save(ART / f"{TOUCH}.png", optimize=True)
    app_icon(rgb).save(APP_ICON, optimize=True)
    print("app icon", APP_ICON.relative_to(ROOT))
    return 0


if __name__ == "__main__":
    sys.exit(main())
