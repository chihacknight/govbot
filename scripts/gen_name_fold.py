#!/usr/bin/env python3
"""Write the one table the tab-name rule folds names with, for all four readers.

A dashboard's name must not look like a built-in tab (For You, Explore, Settings, Add, +). Every
reader folds a name the same way before comparing, from ONE table made here:

  apps/desktop/dashboards/name-fold.json      read by the host (dash_frame.rs) and build_dash_registry.py
  apps/desktop/src/dashboards/nameFold.ts     imported by create.ts (the + panel)
  actions/mcp/src/nameFold.ts                 imported by the MCP server's create_dashboard

The fold of one character c: look c up in `twins` (look-alike letters and digits, listed as
"<from><to>" pairs, upper and lower case both listed, so no reader needs its own lower-casing);
else an ASCII capital becomes lower case; then drop it if it is in an `ignore` range (spaces,
punctuation, marks, invisible characters); else keep it. Only ranges and the table are used, never a
language's own idea of "letter" or "mark", so the four cannot disagree.

  gen_name_fold.py          write the three files
  gen_name_fold.py --check  fail if they are stale (a test runs it). The TypeScript copies are always compared
                            with what the committed JSON renders; the JSON itself is re-made and compared only
                            on a Python with the Unicode version it was made with (otherwise a loud warning)

The tables come from Unicode data (unicodedata): every character whose NFKD, without marks, is ASCII letters,
digits and "+" folds to them (accents, full-width, letter-like U+2100-218F, roman numerals, math letters,
ligatures, super/subscripts); a short hand list adds Cyrillic/Greek/Armenian twins and a few plus signs;
the ignored ranges are Unicode's Default_Ignorable_Code_Point plus the control, format, space, mark,
punctuation and symbol categories.
"""
import json
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
JSON_OUT = ROOT / "apps/desktop/dashboards/name-fold.json"
TS_OUT = [ROOT / "apps/desktop/src/dashboards/nameFold.ts", ROOT / "actions/mcp/src/nameFold.ts"]

# i, I, l, 1 and | all pass for each other, so they are one letter here (and 0 and o). The built-in
# names are folded the same way, so "SettIngs" and "Settlngs" are both "Settings".
ASCII_FOLD = {"i": "l", "I": "l", "1": "l", "|": "l", "0": "o"}
HAND = {
    # Cyrillic, Greek, Armenian and other letters that look like a Latin one (lower case; upper is added below)
    "\u0430": "a", "\u0435": "e", "\u043e": "o", "\u0440": "p", "\u0443": "y", "\u0445": "x", "\u0456": "l", "\u0455": "s",
    "\u0501": "d", "\u057d": "u", "\u0578": "n", "\u04cf": "l", "\u0261": "g", "\u03bf": "o", "\u03c1": "p", "\u03c5": "u",
    "\u03b1": "a", "\u03b5": "e", "\u03b9": "l", "\u03c4": "t", "\u03c7": "x", "\u04af": "y", "\u0131": "l",
    "\u0142": "l", "\u00f8": "o", "\u0111": "d", "\u0458": "l", "\u0576": "n", "\u0561": "w", "\u0251": "a",
    # plus signs that are not NFKC-equivalent to "+"
    "\u2795": "+", "\u271a": "+", "\u271b": "+", "\u271c": "+", "\u1429": "+",
}
# Upper-case twins that are not just the upper case of a lower-case one
HAND_UPPER = {"\u03a5": "y", "\u04ae": "y", "\u0399": "l", "\u0406": "l", "\u04c0": "l", "\u0130": "l", "\u0397": "h", "\u039d": "n", "\u03a1": "p", "\u0392": "b", "\u0395": "e", "\u039f": "o", "\u03a7": "x", "\u0422": "t", "\u041d": "h", "\u041a": "k", "\u041c": "m", "\u0412": "b"}

# Unicode's Default_Ignorable_Code_Point (Unicode 17, from the standard's DerivedCoreProperties; checked
# against node's \p{Default_Ignorable_Code_Point}): invisible whatever they are called, so a name with one
# reads exactly as without it. Python's unicodedata has no such property, so the list is written out.
DEFAULT_IGNORABLE = [
    (0xAD, 0xAD), (0x34F, 0x34F), (0x61C, 0x61C), (0x115F, 0x1160), (0x17B4, 0x17B5), (0x180B, 0x180F), (0x200B, 0x200F),
    (0x202A, 0x202E), (0x2060, 0x206F), (0x3164, 0x3164), (0xFE00, 0xFE0F), (0xFEFF, 0xFEFF), (0xFFA0, 0xFFA0), (0xFFF0, 0xFFF8),
    (0x1BCA0, 0x1BCA3), (0x1D173, 0x1D17A), (0xE0000, 0xE0FFF),
]
# General categories that are dropped from a key: controls and format characters, every kind of space
# and separator, combining marks, punctuation and symbols (except "+").
DROP_CATEGORIES = ("Cc", "Cf", "Zs", "Zl", "Zp", "Mn", "Me", "Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So")
# Compatibility forms that are not worth a table entry: CJK unit squares and the like
SKIP = [(0x3300, 0x33FF), (0xE000, 0xF8FF), (0xD800, 0xDFFF)]


def fold_char(ch):
    """What one character of a compatibility expansion becomes: an ASCII letter, digit or +, or None."""
    if ch.isascii():
        if ch in ASCII_FOLD:
            return ASCII_FOLD[ch]
        return ch.lower() if (ch.isalnum() or ch == "+") else None
    return HAND_ALL.get(ch)


HAND_ALL = dict(HAND)
for _k, _v in list(HAND.items()):
    if _k.upper() != _k and len(_k.upper()) == 1:
        HAND_ALL[_k.upper()] = _v
HAND_ALL.update(HAND_UPPER)


def twins():
    t = {k: v for k, v in HAND_ALL.items()}
    for k, v in ASCII_FOLD.items():
        t[k] = v
    # Every character whose compatibility decomposition (NFKD, accents and other marks dropped) is made of
    # ASCII letters, digits and "+": accented, full-width, enclosed, mathematical, letter-like (U+2100-218F),
    # roman numerals, ligatures, superscripts and subscripts (the "+" ones too).
    for cp in range(0x80, 0x110000):
        if any(lo <= cp <= hi for lo, hi in SKIP):
            continue
        c = chr(cp)
        if c in t:
            continue
        # small capitals (U+1D00 block, U+026A, U+029F ...) are named for the letter they are
        nm = unicodedata.name(c, "")
        if nm.startswith("LATIN LETTER SMALL CAPITAL ") and len(nm.rsplit(" ", 1)[-1]) == 1:
            t[c] = fold_char(nm[-1])
            continue
        d = [x for x in unicodedata.normalize("NFKD", c) if not unicodedata.combining(x)]
        if not d or len(d) > 4:
            continue
        parts = [fold_char(x) for x in d]
        if any(p is None for p in parts):
            continue
        t[c] = "".join(parts)
    return t


def ignore_ranges(t):
    """Merged ranges of everything dropped from a key: default-ignorable code points, and the dropped categories."""
    marks = [False] * 0x110000
    for lo, hi in DEFAULT_IGNORABLE:
        for cp in range(lo, hi + 1):
            marks[cp] = True
    for cp in range(0x110000):
        if not marks[cp] and unicodedata.category(chr(cp)) in DROP_CATEGORIES and chr(cp) not in t and chr(cp) != "+":
            marks[cp] = True
    out, start = [], None
    for cp in range(0x110001):
        on = cp < 0x110000 and marks[cp]
        if on and start is None:
            start = cp
        elif not on and start is not None:
            out.append((start, cp - 1))
            start = None
    return out


def render_ts(twins_str, ignore):
    """The TypeScript copy of a table (the + panel's and the MCP server's), from its two fields."""
    return ("// Generated by scripts/gen_name_fold.py from the one name-fold table. Do not edit.\n"
            "export const NAME_FOLD: { twins: string; ignore: [number, number][] } = "
            + json.dumps({"twins": twins_str, "ignore": [list(r) for r in ignore]}, ensure_ascii=True) + ";\n")


def build():
    t = twins()
    ignore = ignore_ranges(t)
    pairs = " ".join(k + v for k, v in sorted(t.items(), key=lambda kv: ord(kv[0])))
    table = {"about": "Generated by scripts/gen_name_fold.py. Do not edit.", "unicode": unicodedata.unidata_version, "twins": pairs, "ignore": [list(r) for r in ignore]}
    return json.dumps(table, indent=1, ensure_ascii=True) + "\n", render_ts(pairs, ignore)


def stale_ts(table, paths=TS_OUT):
    """The TypeScript copies that are not what `table` (the committed JSON) renders. Needs no Unicode data."""
    want = render_ts(table["twins"], table["ignore"])
    return [str(p.relative_to(ROOT)) for p in paths if not p.exists() or p.read_text(encoding="utf-8") != want]


def main():
    if "--check" in sys.argv:
        # Always: the TypeScript copies must be exactly what the committed JSON renders (no Unicode data needed;
        # the host and the registry builder read the JSON itself).
        table = json.loads(JSON_OUT.read_text(encoding="utf-8")) if JSON_OUT.exists() else None
        bad = stale_ts(table) if table else [str(JSON_OUT.relative_to(ROOT)) + " (missing)"]
        if bad:
            print("stale, run scripts/gen_name_fold.py:", ", ".join(bad))
            sys.exit(1)
        made = table.get("unicode")
        if made != unicodedata.unidata_version:
            # Making the table needs this Python's Unicode data; another version would make a different one.
            print(f"WARNING: not regenerating the table: it was made with Unicode {made}, this Python has {unicodedata.unidata_version}. "
                  "The TypeScript copies match the committed JSON; the JSON itself was not re-checked.")
            return
        js, _ = build()
        if JSON_OUT.read_text(encoding="utf-8") != js:
            print("stale, run scripts/gen_name_fold.py:", str(JSON_OUT.relative_to(ROOT)))
            sys.exit(1)
        print("name fold is current")
        return
    js, ts = build()
    for p, text in [(JSON_OUT, js)] + [(p, ts) for p in TS_OUT]:
        p.write_text(text, encoding="utf-8")
        print("wrote", p.relative_to(ROOT))


if __name__ == "__main__":
    main()
