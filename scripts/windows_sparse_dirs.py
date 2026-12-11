"""Folders a Windows checkout of this repo can hold: the cone for `git sparse-checkout set`.

Windows file names cannot contain ':', and some test data here can't be checked out there
(`country:us/state:wy/...`, `jurisdiction_ocd-...-country:us-....json`). Reads every tracked
path on stdin (`git ls-tree -r --name-only HEAD`) and prints folders that cover everything
else. A folder holding a ':' name directly is left out whole, so with `--sparse-index` git
never writes a ':' name into the index either.

`--write-the-rest <ref>` then writes the files left out, with ':' as '_': govbot's Windows
layout, so the test data is there as govbot reads it on Windows.
"""

import sys


def cone_dirs(paths):
    tree = {}
    for path in paths:
        node = tree
        for part in path.split("/")[:-1]:
            node = node.setdefault(part, {})
        node.setdefault(None, []).append(path.rsplit("/", 1)[-1])

    def has_colon(node):
        return any(":" in f for f in node.get(None, [])) or any(
            ":" in k or has_colon(v) for k, v in node.items() if k is not None
        )

    out = []

    def walk(node, prefix):
        for name, child in sorted((k, v) for k, v in node.items() if k is not None):
            path = prefix + name
            if not has_colon(child):
                out.append(path)
            elif not any(":" in f for f in child.get(None, [])) and not any(
                ":" in k for k in child if k is not None
            ):
                walk(child, path + "/")
            # else: a ':' name sits right in this folder; leave the folder out.

    walk(tree, "")
    return out


def windows_name(path):
    """Where a file left out of the sparse checkout goes: govbot's Windows layout, ':' as '_'."""
    return path.replace(":", "_")


def write_the_rest(ref):
    """Write every regular file the sparse checkout left out, under its Windows name, so the
    test data is there in the layout govbot uses on Windows. Symlinks are skipped, as govbot
    skips them."""
    import os
    import subprocess

    listing = subprocess.run(
        ["git", "ls-tree", "-r", "-z", ref], check=True, capture_output=True
    ).stdout.decode()
    written = 0
    for entry in filter(None, listing.split("\0")):
        meta, path = entry.split("\t", 1)
        mode, kind, oid = meta.split()
        if kind != "blob" or mode not in ("100644", "100755") or os.path.exists(path):
            continue
        target = windows_name(path)
        os.makedirs(os.path.dirname(target) or ".", exist_ok=True)
        with open(target, "wb") as out:
            out.write(subprocess.run(["git", "cat-file", "blob", oid], check=True, capture_output=True).stdout)
        written += 1
    print(f"wrote {written} files under their Windows names", file=sys.stderr)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--write-the-rest"]:
        write_the_rest(sys.argv[2])
    else:
        print("\n".join(cone_dirs(line.strip() for line in sys.stdin if line.strip())))
