"""Folders a Windows checkout of this repo can hold: the cone for `git sparse-checkout set`.

Windows file names cannot contain ':', and some test data here can't be checked out there
(`country:us/state:wy/...`, `jurisdiction_ocd-...-country:us-....json`). Reads every tracked
path on stdin (`git ls-tree -r --name-only HEAD`) and prints folders that cover everything
else. A folder holding a ':' name directly is left out whole, so with `--sparse-index` git
never writes a ':' name into the index either.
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


if __name__ == "__main__":
    print("\n".join(cone_dirs(line.strip() for line in sys.stdin if line.strip())))
