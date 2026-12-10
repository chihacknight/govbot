"""Sizes of the generated files: total, status lines vs content lines, and compressed (zlib, like git's
loose objects, and xz over the whole session as a stand-in for a packed clone).
usage: python3 -I measure.py --out <dir> <st> ...
"""
import glob, json, lzma, sys, zlib

OUT = sys.argv[sys.argv.index("--out") + 1]
for st in [a for a in sys.argv[1:] if a not in ("--out", OUT)]:
    files = sorted(glob.glob(f"{OUT}/{st}/*/*/extracted_text.jsonl"))
    total = status = text = zl = 0
    lz = lzma.LZMACompressor(preset=6)
    packed = 0
    for f in files:
        b = open(f, "rb").read()
        total += len(b)
        zl += len(zlib.compress(b, 6))
        packed += len(lz.compress(b))
        for raw in b.splitlines():
            d = json.loads(raw)
            if d["status"] != "have":
                status += len(raw) + 1
            text += len((d["text"] or "").encode())
    packed += len(lz.flush())
    print(f"{st}: {len(files)} bills, {total/1e6:.1f} MB on disk; status/link lines {status/1e6:.1f} MB "
          f"({100*status/total:.0f}%); words themselves {text/1e6:.1f} MB; zlib per file {zl/1e6:.1f} MB; "
          f"whole session xz {packed/1e6:.1f} MB")
