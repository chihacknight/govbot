"""Check everything build.py wrote for one state's session; build.py runs this at the end of every run and
saves the result beside the output as <out>/<st>.checks.json.

What is checked:
- every substance.jsonl: valid against schemas/govbot.substance.schema.json; ids unique; every source has a
  line; the bill key and the originals' paths belong to the bill's own folder; decision 2's fields filled
  where they must be ('have' has content, extracted text says what wasn't checked and by what, a failure
  says why); one made_by for the whole run;
- the files: one per bill this run built, and no other substance.jsonl under the session (a leftover from an
  earlier run would otherwise look like this run's output);
- <st>.stats.json: its bill and line counts match the files;
- every original a line points to: it has a sha256; it is present (in the repo, or in <st>.documents.json to
  be added) and its size is right, for all of them; its sha256 is right, all of them re-hashed unless
  --rehash-sample N is given (then N, at random; N must be 1 or more);
- <st>.documents.json: each file to add has its blob, the blob hashes to its name, a line points to it, no
  two share a path (ignoring case: a clone on macOS ignores it), and none would overwrite a different file
  already in the repo or differ from one only in case;
- parsing_failed per source: of the documents govbot holds for that source, how many it couldn't read.
  Flagged above FLAG_SHARE, so a reader or extractor problem shows before the lines are committed; the run
  fails above FAIL_SHARE, so a broken reader can't be committed by a run nobody reads. The other reasons for
  tried_failed are counted beside it.

usage: python3 check.py <st> --repo <data repo> --out <dir> [--rehash-sample N]
       (run with the venv that has jsonschema; exits 1 when a check fails)
"""
import glob, hashlib, json, os, random, sys, collections, datetime
import jsonschema

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCES = ["state_title", "state_tags", "state_statutes", "state_summary", "sponsor_statement", "fiscal_note",
           "committee_report", "state_text", "pdf_text", "amendment_text", "amendment_summary"]
FLAG_SHARE, FLAG_MIN = 0.05, 3  # parsing_failed: flagged when over 5% of the held documents, and at least 3
FAIL_SHARE, FAIL_MIN = 0.5, 10  # ... and the run fails at 50% or more, and at least 10


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run(st, repo, out, built=None, rehash_sample=None):
    """built: the bill folders this run wrote (from build.py); None when run on its own."""
    if rehash_sample is not None and rehash_sample < 1:
        raise ValueError("rehash_sample must be 1 or more (None re-hashes every original)")
    cfg = json.load(open(f"{HERE}/states.json"))[st]
    sess = cfg["session"]
    rel_base = f"country:us/state:{st}/sessions/{sess}/bills"
    schema = json.load(open(f"{HERE}/../../schemas/govbot.substance.schema.json"))
    v = jsonschema.Draft202012Validator(schema)
    errs = collections.Counter()
    problems = collections.defaultdict(list)  # kind -> where

    def problem(kind, where):
        problems[kind].append(where)

    files = sorted(glob.glob(f"{out}/{st}/{sess}/*/substance.jsonl"))
    on_disk = {f.split("/")[-2] for f in files}
    stats_path = f"{out}/{st}.stats.json"
    stats = json.load(open(stats_path)) if os.path.exists(stats_path) else None
    if built is None and stats is not None and not stats.get("limit"):  # on its own: every bill with metadata.json
        built = {b for b in os.listdir(f"{repo}/{rel_base}") if os.path.exists(f"{repo}/{rel_base}/{b}/metadata.json")}
    if built is not None:
        for b in sorted(set(built) - on_disk):
            problem("bill built but no file", b)
        for b in sorted(on_disk - set(built)):
            problem("file not from this run (a leftover?)", b)

    originals = collections.defaultdict(list)  # path -> [(sha256, bytes, where)]
    made_by, n_lines = collections.Counter(), 0
    pf = collections.defaultdict(lambda: {"held": 0, "parsing_failed": 0})
    tf_reasons = collections.defaultdict(collections.Counter)
    for f in files:
        b = f.split("/")[-2]
        ids, srcs = set(), set()
        for n, raw in enumerate(open(f, encoding="utf-8")):
            where = f"{st}/{sess}/{b}:{n + 1}"
            d = json.loads(raw)
            n_lines += 1
            for e in v.iter_errors(d):
                errs[e.message[:80]] += 1
            if d.get("id") in ids:
                problem("duplicate id", f"{where} {d['id']}")
            ids.add(d.get("id")); srcs.add(d.get("source"))
            made_by[d.get("made_by")] += 1
            if d.get("bill") != f"{st}~{sess}~{b}":
                problem("bill key isn't the folder's", f"{where} {d.get('bill')}")
            if d["status"] == "have" and not (d["text"] or d["items"]):
                problem("'have' with no content", where)
            # decision 2: words read out of a document always say what wasn't checked, and by what;
            # a failure always says why.
            if d["how"] in ("extracted", "cut_from_text") and not d["not_checked"]:
                problem("extracted with an empty not_checked", where)
            if (d["how"] in ("extracted", "cut_from_text")) != (d["extractor"] is not None):
                problem(f"extractor doesn't match how={d['how']}", where)
            if d["status"] == "tried_failed" and not d["caveats"]:
                problem("tried_failed without a reason", where)
            codes = {c["code"] for c in d["caveats"]}
            o = d["original"]
            if o and not o.get("sha256"):
                problem("original without a sha256", f"{where} {o.get('path')}")
            elif o:
                if not o["path"].startswith(f"{rel_base}/{b}/"):
                    problem("original outside the bill's folder", f"{where} {o['path']}")
                originals[o["path"]].append((o["sha256"], o.get("bytes"), where))
                if d["status"] in ("have", "tried_failed"):  # a document govbot holds and read, or tried to
                    pf[d["source"]]["held"] += 1
                    pf[d["source"]]["parsing_failed"] += "parsing_failed" in codes
            if d["status"] == "tried_failed":
                for c in codes:
                    tf_reasons[d["source"]][c] += 1
        for s in sorted(set(SOURCES) - srcs):
            problem("source missing", f"{st}/{sess}/{b} {s}")
    if len(made_by) > 1:
        problem("more than one made_by", str(dict(made_by)))
    if stats is not None and (stats["bills"], stats["lines"]) != (len(files), n_lines):
        problem("stats.json doesn't match the files", f"stats {stats['bills']} bills {stats['lines']} lines; "
                                                      f"files {len(files)} bills {n_lines} lines")

    # Fetched documents (build.py --documents) aren't in the repo until they are added with the lines: their
    # originals are re-hashed from the fetch's blobs, by the list build.py wrote.
    to_add, docs = {}, None
    if os.path.exists(f"{out}/{st}.documents.json"):
        m = json.load(open(f"{out}/{st}.documents.json"))
        docs = {"files": len(m["files"]), "bytes": sum(x["bytes"] for x in m["files"])}
        for p, k in collections.Counter(x["path"].lower() for x in m["files"]).items():
            if k > 1:
                problem("two documents to add share a path (ignoring case)", p)
        in_dir = {}  # a folder in the repo -> the names already in it
        for x in m["files"]:
            blob = f"{m['blobs']}/{x['blob']}"
            to_add[x["path"]] = blob
            if not os.path.exists(blob):
                problem("blob missing", blob)
            elif sha256_of(blob) != x["blob"]:
                problem("blob doesn't hash to its name", blob)
            if x["path"] not in originals:
                problem("document to add that no line points to", x["path"])
            in_repo = f"{repo}/{x['path']}"
            if os.path.exists(in_repo) and sha256_of(in_repo) != x["blob"]:
                problem("document to add would overwrite a different file in the repo", x["path"])
            d, name = x["path"].rsplit("/", 1)
            if d not in in_dir:
                in_dir[d] = set(os.listdir(f"{repo}/{d}")) if os.path.isdir(f"{repo}/{d}") else set()
            if any(n != name and n.lower() == name.lower() for n in in_dir[d]):
                problem("document to add differs only in case from a file in the repo", x["path"])

    paths = sorted(originals)
    for p in paths:
        if len({s for s, _, _ in originals[p]}) > 1:
            problem("lines give one original different checksums", p)
    present = []
    for p in paths:  # every original: there, and the right size
        sha, size, where = originals[p][0]
        f = to_add.get(p) or f"{repo}/{p}"
        if not os.path.exists(f):
            problem("original neither in the repo nor to be added", f"{where} {p}")
            continue
        if size is None or os.path.getsize(f) != size:
            problem("original's size is wrong or missing", f"{where} {p}")
        present.append(p)
    if rehash_sample is not None:  # its sha256: all, or a sample
        random.seed(1)
        present = random.sample(present, min(rehash_sample, len(present)))
    rehashed = 0
    for p in present:
        sha, _, where = originals[p][0]
        if sha256_of(to_add.get(p) or f"{repo}/{p}") != sha:
            problem("original's sha256 is wrong", f"{where} {p}")
        rehashed += 1

    parsing, flags = {}, []
    for s, c in sorted(pf.items()):
        share = c["parsing_failed"] / c["held"] if c["held"] else 0
        flagged = share > FLAG_SHARE and c["parsing_failed"] >= FLAG_MIN
        failed = share >= FAIL_SHARE and c["parsing_failed"] >= FAIL_MIN
        parsing[s] = {**c, "share": round(share, 4), "flagged": flagged, "failed": failed}
        if failed:
            problem("most held documents couldn't be read", f"{s}: {c['parsing_failed']} of {c['held']} parsing_failed "
                    f"({share:.1%}; the run fails at {FAIL_SHARE:.0%} and {FAIL_MIN})")
        elif flagged:
            flags.append(f"{st} {s}: {c['parsing_failed']} of {c['held']} held documents couldn't be read "
                         f"(parsing_failed, {share:.1%}; flagged above {FLAG_SHARE:.0%})")
    n_problems = sum(len(x) for x in problems.values())
    return {
        "state": st, "session": sess,
        "checked_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "ok": not errs and not n_problems,
        "files": len(files), "lines": n_lines, "made_by": sorted(k for k in made_by if k),
        "schema_errors": sum(errs.values()), "schema_error_kinds": dict(errs.most_common(20)),
        "problems": n_problems,
        "problem_kinds": {k: {"count": len(x), "first": x[:20]} for k, x in sorted(problems.items())},
        "originals": {"distinct": len(originals), "rehashed": rehashed,
                      "rehash": "all" if rehash_sample is None else f"a sample of {rehash_sample}"},
        "documents_to_add": docs,
        "parsing_failed": {"flag_when": f"over {FLAG_SHARE:.0%} of the held documents, and at least {FLAG_MIN}",
                           "fail_when": f"{FAIL_SHARE:.0%} or more of them, and at least {FAIL_MIN}",
                           "by_source": parsing},
        "tried_failed_reasons": {s: dict(c.most_common()) for s, c in sorted(tf_reasons.items())},
        "flags": flags,
    }


def summary(r):
    first = [f"{k}: {v['first'][0]}" for k, v in r["problem_kinds"].items()][:3]
    return (f"{r['state']} checks {'ok' if r['ok'] else 'FAILED'}: files {r['files']} lines {r['lines']} "
            f"schema errors {r['schema_errors']} problems {r['problems']}{' ' + str(first) if first else ''} "
            f"originals re-hashed {r['originals']['rehashed']} of {r['originals']['distinct']} ({r['originals']['rehash']})"
            + "".join(f"\nFLAG: {x}" for x in r["flags"]))


if __name__ == "__main__":
    st = sys.argv[1]
    sample = int(sys.argv[sys.argv.index("--rehash-sample") + 1]) if "--rehash-sample" in sys.argv else None
    out = sys.argv[sys.argv.index("--out") + 1]
    r = run(st, sys.argv[sys.argv.index("--repo") + 1], out, rehash_sample=sample)
    json.dump(r, open(f"{out}/{st}.checks.json", "w"), indent=1)
    print(summary(r))
    sys.exit(0 if r["ok"] else 1)
