"""Check every generated substance.jsonl: valid against schemas/govbot.substance.schema.json, one line per
source at least, ids unique, decision 2's fields filled where they must be, originals' checksums right (a
sample re-hashed from the data repo).
usage: python3 check.py <st> --repo <data repo> --out <dir>   (run with the venv that has jsonschema)
"""
import glob, hashlib, json, os, random, sys, collections
import jsonschema

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = sys.argv[sys.argv.index("--repo") + 1]
OUT = sys.argv[sys.argv.index("--out") + 1]
SOURCES = ["state_title", "state_tags", "state_statutes", "state_summary", "sponsor_statement", "fiscal_note",
           "committee_report", "state_text", "pdf_text", "amendment_text", "amendment_summary"]
st = sys.argv[1]
schema = json.load(open(f"{HERE}/../../schemas/govbot.substance.schema.json"))
v = jsonschema.Draft202012Validator(schema)
files = sorted(glob.glob(f"{OUT}/{st}/*/*/substance.jsonl"))
errs, problems, originals = collections.Counter(), [], []
for f in files:
    ids, srcs = set(), set()
    for n, raw in enumerate(open(f, encoding="utf-8")):
        d = json.loads(raw)
        for e in v.iter_errors(d):
            errs[e.message[:80]] += 1
        if d["id"] in ids:
            problems.append(f"duplicate id {d['id']} in {f}")
        ids.add(d["id"]); srcs.add(d["source"])
        if d["status"] == "have" and not (d["text"] or d["items"]):
            problems.append(f"'have' with no content: {f}:{n+1}")
        # decision 2: words read out of a document always say what wasn't checked, and by what;
        # a failure always says why.
        if d["how"] in ("extracted", "cut_from_text") and not d["not_checked"]:
            problems.append(f"extracted with an empty not_checked: {f}:{n+1}")
        if (d["how"] in ("extracted", "cut_from_text")) != (d["extractor"] is not None):
            problems.append(f"extractor doesn't match how={d['how']}: {f}:{n+1}")
        if d["status"] == "tried_failed" and not d["caveats"]:
            problems.append(f"tried_failed without a reason: {f}:{n+1}")
        if d["original"] and d["original"].get("bytes"):
            originals.append(d["original"])
    if set(SOURCES) - srcs:
        problems.append(f"missing sources {set(SOURCES) - srcs} in {f}")
random.seed(1)
bad = 0
for o in random.sample(originals, min(200, len(originals))):
    p = f"{REPO}/{o['path']}"
    if hashlib.sha256(open(p, "rb").read()).hexdigest() != o["sha256"]:
        bad += 1
print(st, "files", len(files), "schema errors", sum(errs.values()), dict(errs.most_common(3)), "problems", len(problems),
      problems[:3], "originals re-hashed", min(200, len(originals)), "mismatched", bad)
