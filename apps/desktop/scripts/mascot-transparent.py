"""Make the mascot's paper background transparent: assets/govbot.png -> assets/govbot-clear.png.

Nothing is drawn or generated: pixels are only made transparent. Starting from the image's
edges, it clears every connected near-white pixel, so the fill stops at the pencil outline and
the robot's own white body stays opaque (a plain "white -> transparent" pass would hollow it
out). The cut edge is softened by under a pixel.

Usage (from apps/desktop, needs Pillow): python scripts/mascot-transparent.py
"""
from collections import deque
from PIL import Image, ImageFilter

PAPER = 228  # lighter than this on every channel counts as paper

img = Image.open("assets/govbot.png").convert("RGBA")
w, h = img.size
px = img.load()
seen = bytearray(w * h)
q = deque([(x, y) for x in range(w) for y in (0, h - 1)] + [(x, y) for y in range(h) for x in (0, w - 1)])
while q:
    x, y = q.popleft()
    i = y * w + x
    if seen[i]:
        continue
    seen[i] = 1
    r, g, b, _ = px[x, y]
    if min(r, g, b) < PAPER:
        continue
    px[x, y] = (r, g, b, 0)
    for nx, ny in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
        if 0 <= nx < w and 0 <= ny < h and not seen[ny * w + nx]:
            q.append((nx, ny))
img.putalpha(img.getchannel("A").filter(ImageFilter.GaussianBlur(0.6)))
img.save("assets/govbot-clear.png", optimize=True)
print(img.size)
