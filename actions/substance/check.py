"""Check everything build.py wrote for one state's session; build.py runs this at the end of every run and
saves the result beside the output as <out>/<st>.checks.json.

What is checked:
- every substance.jsonl: valid against schemas/govbot.substance.schema.json; ids unique; every source has a
  line; the bill key and the originals' paths belong to the bill's own folder; decision 2's fields filled
  where they must be ('have' has content, extracted text says what wasn't checked and by what, a failure
  says why); one made_by for the whole run (lines kept from an earlier run by --carry-over keep theirs);
- the files: one per bill this run built, and no other substance.jsonl under the session (a leftover from an
  earlier run would otherwise look like this run's output);
- <st>.stats.json: its bill and line counts match the files;
- every original a line points to: it has a sha256; it is present (in the repo, or in <st>.documents.json to
  be added) and its size is right, for all of them; its sha256 is right, all of them re-hashed unless
  --rehash-sample N is given (then N, at random; N must be 1 or more);
- <st>.documents.json: each file to add has its blob, the blob hashes to its name, a line points to it, no
  two share a path (ignoring case: a clone on macOS ignores it), and none would overwrite a different file
  already in the repo or differ from one only in case;
- parsing_failed and placeholder_only per source: of the documents govbot holds for that source, how many
  it couldn't read, and how many were only the state's placeholder. Flagged above FLAG_SHARE, so a reader or
  extractor problem shows before the lines are committed; the run fails at FAIL_SHARE, so a broken reader
  can't be committed by a run nobody reads. The other reasons for tried_failed are counted beside them;
- the same text in many bills: a text read from a document (at least REPEAT_CHARS long, compared with
  digits and spacing ignored) that appears in REPEAT_BILLS or more bills of the session is flagged, with its
  first 80 characters: a state's placeholder or error page shows up even when no setting knows it yet. A
  group matching the state's expected_repeats (states.json, e.g. IL's shell bills) is listed under
  'expected' with its pattern and why, not flagged: known noise stays named, never hidden;
- an abstract whose note no setting names (stats.json abstracts_unmapped) is flagged: it has no line;
- a source_map.csv text the lines print with a literal '{' or '}' (stats.json printed_braces: an unfilled
  placeholder such as {bill}) is flagged. test_build.py refuses one in CI; a run only flags it, since the data
  is right and only the pointer is poor;
- with settings, a document whose note matches no document rule (states.json document_sources; a rule that skips
  is a match) is flagged, by note (digits ignored, so IL's 'AM1030246', 'AM1030332' ... are one), with its bills:
  it has no line, so its source can say none_for_this_bill while the document is there (a new kind of document
  mid-session). A flag, not a failure: every line written is still right, and stopping extract would hold back
  every other bill's lines. Versions need no such check: one no rule names is read as the bill's text, so it
  always has a line. Each flag has a kind in flag_kinds (what it's about, without counts or examples): extract
  keeps the flags a night by it, and adds up documents_no_rule.

usage: python3 check.py <st> --repo <data repo> --out <dir> [--rehash-sample N]
       (run with the venv that has jsonschema; exits 1 when a check fails)
"""
import glob, hashlib, json, os, random, re, sys, collections, datetime

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import sessions
import jsonschema

HERE = os.path.dirname(os.path.abspath(__file__))
SOURCES = ["state_title", "state_tags", "state_statutes", "state_summary", "sponsor_statement", "fiscal_note",
           "committee_report", "state_text", "pdf_text", "amendment_text", "amendment_summary"]
FLAG_SHARE, FLAG_MIN = 0.05, 3  # parsing_failed: flagged when over 5% of the held documents, and at least 3
FAIL_SHARE, FAIL_MIN = 0.5, 10  # ... and the run fails at 50% or more, and at least 10
UNREAD = ("parsing_failed", "placeholder_only")
NOT_RECORDED = "not recorded"  # build.py's: an extractor field extract didn't record
REPEAT_BILLS, REPEAT_CHARS = 5, 100  # the same text in 5 or more bills is flagged


def sha256_of(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def run(st, repo, out, built=None, rehash_sample=None, session=None, files_root=None):
    """built: the bill folders this run wrote (from build.py); None when run on its own.
    files_root: where the originals are, at their paths, when not in the repo (build.py --files-root)."""
    if rehash_sample is not None and rehash_sample < 1:
        raise ValueError("rehash_sample must be 1 or more (None re-hashes every original)")
    cfg = sessions.settings(st)
    stats_path = f"{out}/{st}.stats.json"
    stats = json.load(open(stats_path)) if os.path.exists(stats_path) else None
    # The session build.py ran on (its stats say); on its own, the repo's only session.
    sess = (stats or {}).get("session") or sessions.pick(repo, st, session)
    rel_base = sessions.bills_base(st, sess)
    schema = json.load(open(f"{HERE}/../../schemas/govbot.substance.schema.json"))
    v = jsonschema.Draft202012Validator(schema)
    errs = collections.Counter()
    problems = collections.defaultdict(list)  # kind -> where

    def problem(kind, where):
        problems[kind].append(where)

    files = sorted(glob.glob(f"{out}/{st}/{sess}/*/substance.jsonl"))
    on_disk = {f.split("/")[-2] for f in files}
    if built is None and stats is not None and not stats.get("limit"):  # on its own: every bill with metadata.json
        built = {b for b in os.listdir(f"{repo}/{rel_base}") if os.path.exists(f"{repo}/{rel_base}/{b}/metadata.json")}
    if built is not None:
        for b in sorted(set(built) - on_disk):
            problem("bill built but no file", b)
        for b in sorted(on_disk - set(built)):
            problem("file not from this run (a leftover?)", b)

    originals = collections.defaultdict(list)  # path -> [(sha256, bytes, where)]
    made_by, made_by_carried, n_lines = collections.Counter(), collections.Counter(), 0
    pf = collections.defaultdict(lambda: dict.fromkeys(("held",) + UNREAD, 0))
    repeated = {}  # normalized text's sha256 -> {bills, source, start}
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
            # kept from an earlier run (--carry-over): its own made_by. Only a line of a kind a run carries whose
            # made_by isn't this run's: a line this run made still has to say this run made it.
            if sessions.carried_kind(d) and d.get("made_by") != (stats or {}).get("made_by"):
                made_by_carried[d.get("made_by")] += 1
            else:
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
            e = d["extractor"]
            if e and (NOT_RECORDED in (e["tool_used"], e["version"])) != ("extractor_not_recorded" in {c["code"] for c in d["not_checked"]}):
                problem("extractor 'not recorded' and not_checked's extractor_not_recorded disagree", where)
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
                    for u in UNREAD:
                        pf[d["source"]][u] += u in codes
            if d["status"] == "have" and d["how"] == "extracted" and len(d["text"] or "") >= REPEAT_CHARS:
                k = hashlib.sha256(re.sub(r"\s+", " ", re.sub(r"\d+", "#", d["text"].lower())).strip().encode()).hexdigest()
                rep = repeated.setdefault(k, {"bills": set(), "sources": collections.Counter(), "start": d["text"][:80], "text": d["text"]})
                rep["bills"].add(b); rep["sources"][d["source"]] += 1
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
        f = to_add.get(p) or f"{files_root or repo}/{p}"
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
        if sha256_of(to_add.get(p) or f"{files_root or repo}/{p}") != sha:
            problem("original's sha256 is wrong", f"{where} {p}")
        rehashed += 1

    unread, flags, flag_kinds = {}, [], []

    def flag(kind, text):  # kind: what the flag is about, without its counts or examples (extract keys on it)
        flags.append(text)
        flag_kinds.append(kind)

    for s, c in sorted(pf.items()):
        unread[s] = {"held": c["held"]}
        for u in UNREAD:
            share = c[u] / c["held"] if c["held"] else 0
            flagged = share > FLAG_SHARE and c[u] >= FLAG_MIN
            failed = share >= FAIL_SHARE and c[u] >= FAIL_MIN
            unread[s][u] = {"count": c[u], "share": round(share, 4), "flagged": flagged, "failed": failed}
            what = "couldn't be read" if u == "parsing_failed" else "were only the state's placeholder"
            if failed:
                problem(f"most held documents {what}", f"{s}: {c[u]} of {c['held']} {u} "
                        f"({share:.1%}; the run fails at {FAIL_SHARE:.0%} and {FAIL_MIN})")
            elif flagged:
                flag(f"unread:{s}:{u}", f"{st} {s}: {c[u]} of {c['held']} held documents {what} ({u}, {share:.1%}; "
                     f"flagged above {FLAG_SHARE:.0%})")
    reps = sorted((r for r in repeated.values() if len(r["bills"]) >= REPEAT_BILLS), key=lambda r: -len(r["bills"]))
    expected = collections.OrderedDict((x["pattern"], {"why": x["why"], "groups": 0, "bills": 0, "first": []})
                                       for x in cfg.get("expected_repeats", []))
    unexpected = []
    for r in reps:
        hit = next((p for p in expected if re.search(p, r["text"])), None)
        if hit:
            e = expected[hit]; e["groups"] += 1; e["bills"] += len(r["bills"])
            if len(e["first"]) < 5:
                e["first"].append({"bills": len(r["bills"]), "start": r["start"], "examples": sorted(r["bills"])[:3]})
        else:
            unexpected.append(r)
    reps = unexpected
    for r in reps[:5]:
        flag(f"repeated_text:{r['start'][:60]}",
             f"{st}: the same text in {len(r['bills'])} bills ({', '.join(r['sources'])}): {r['start']!r}")
    if len(reps) > 5:
        # named here, not only in checks.json's repeated_texts: extract's run deletes that file
        named = "; ".join(f"{r['start'][:60]!r} ({len(r['bills'])} bills)" for r in reps[5:25])
        flag("repeated_texts_more", f"{st}: {len(reps) - 5} more text{'s' if len(reps) > 6 else ''} repeated in "
             f"{REPEAT_BILLS}+ bills: {named}"
             + (f"; and {len(reps) - 25} more" if len(reps) > 25 else ""))
    # --carry-over: lines kept from the bill's current file that this run left out, named (not a failure: the
    # bill's data changed). A dropped document line can leave an original on files that no line names now.
    carried_out = {k: (stats or {}).get(k) or [] for k in ("carried_over_superseded", "carried_over_dropped")}
    if carried_out["carried_over_superseded"]:
        flag("carried_over_superseded", f"{st}: {len(carried_out['carried_over_superseded'])} carried earlier-scrape "
             f"lines left out: the bill's own data has that source now "
             f"(e.g. {carried_out['carried_over_superseded'][0]})")
    if carried_out["carried_over_dropped"]:
        flag("carried_over_dropped", f"{st}: {len(carried_out['carried_over_dropped'])} carried document lines left "
             f"out: the document isn't listed at that link any more (e.g. {carried_out['carried_over_dropped'][0]})")
    for note, n in sorted(((stats or {}).get("abstracts_unmapped") or {}).items()):
        flag(f"abstracts_unmapped:{note}",
             f"{st}: {n} abstracts with the note {note!r}, which states.json doesn't name: they have no line")
    for x in (stats or {}).get("printed_braces") or []:
        flag(f"printed_braces:{x['source']}:{x['field']}", f"{st} {x['source']}: the source map's {x['field']} prints "
             f"a literal brace (the builder fills no placeholders): {x['text'][:120]!r}")
    no_rule = documents_no_rule(cfg, f"{repo}/{rel_base}", sorted(on_disk))
    for shape, e in list(no_rule.items())[:NO_RULE_FLAGS]:
        notes = repr(e["notes"][0]) + (f" and {len(e['notes']) - 1} more like it" if len(e["notes"]) > 1 else "")
        one = e["count"] == 1
        flag(f"documents_no_rule:{shape}", f"{st}: {e['count']} document{'' if one else 's'} with the note {notes} in "
             f"{len(e['bills'])} bill{'s' if len(e['bills']) != 1 else ''} (e.g. {', '.join(e['bills'][:3])}) "
             f"match{'es' if one else ''} no document rule in states.json: {'it has' if one else 'they have'} no line")
    rest = list(no_rule.values())[NO_RULE_FLAGS:]
    if rest:  # named here, not only in checks.json: extract's run deletes that file
        named = "; ".join(f"{e['notes'][0]!r} ({e['count']}, e.g. {e['bills'][0]})" for e in rest[:NO_RULE_NAMED])
        flag("documents_no_rule_more", f"{st}: {len(rest)} more document notes match no document rule in states.json, "
             f"so their documents have no line: {named}"
             + (f"; and {len(rest) - NO_RULE_NAMED} more" if len(rest) > NO_RULE_NAMED else ""))
    n_problems = sum(len(x) for x in problems.values())
    return {
        "state": st, "session": sess,
        "checked_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
        "ok": not errs and not n_problems,
        "files": len(files), "lines": n_lines, "made_by": sorted(k for k in made_by if k),
        "made_by_carried_lines": sorted(k for k in made_by_carried if k),
        "carried_left_out": carried_out,
        "schema_errors": sum(errs.values()), "schema_error_kinds": dict(errs.most_common(20)),
        "problems": n_problems,
        "problem_kinds": {k: {"count": len(x), "first": x[:20]} for k, x in sorted(problems.items())},
        "originals": {"distinct": len(originals), "rehashed": rehashed,
                      "rehash": "all" if rehash_sample is None else f"a sample of {rehash_sample}"},
        "documents_to_add": docs,
        "unread": {"codes": list(UNREAD), "flag_when": f"over {FLAG_SHARE:.0%} of the held documents, and at least {FLAG_MIN}",
                   "fail_when": f"{FAIL_SHARE:.0%} or more of them, and at least {FAIL_MIN}", "by_source": unread},
        "repeated_texts": {"flag_when": f"the same text (digits and spacing ignored, {REPEAT_CHARS}+ characters) in {REPEAT_BILLS}+ bills",
                           "found": [{"bills": len(r["bills"]), "sources": dict(r["sources"]), "start": r["start"],
                                      "examples": sorted(r["bills"])[:5]} for r in reps[:50]],
                           "expected": [{"pattern": p, **e} for p, e in expected.items()]},
        "tried_failed_reasons": {s: dict(c.most_common()) for s, c in sorted(tf_reasons.items())},
        "documents_no_rule": {shape: {"count": e["count"], "notes": e["notes"][:5], "bills": len(e["bills"]),
                                      "first": e["bills"][:20]} for shape, e in no_rule.items()},
        "flags": flags,
        "flag_kinds": flag_kinds,
    }


NO_RULE_FLAGS = 5  # notes flagged one by one; the rest in one flag naming up to NO_RULE_NAMED (all in documents_no_rule)
NO_RULE_NAMED = 20


def documents_no_rule(cfg, bills_dir, bills):
    """{the note with its digits as '#': {count, notes, bills}} of the documents in these bills' metadata.json whose
    note matches no document rule, most documents first; {} for a state with no settings (its documents make its
    status lines 'unsure'). Matched as build.py matches them (first_match: re.search on the note)."""
    if not cfg:
        return {}
    rules = cfg.get("document_sources", [])
    found = collections.defaultdict(lambda: {"count": 0, "notes": [], "bills": []})
    for b in bills:
        p = f"{bills_dir}/{b}/metadata.json"
        if not os.path.exists(p):
            continue
        with open(p, encoding="utf-8") as f:
            docs = json.load(f).get("documents") or []
        for d in docs:
            note = d.get("note", "")
            if not any(re.search(r["match"], note or "") for r in rules):
                e = found[re.sub(r"\d+", "#", note)]
                e["count"] += 1
                if note not in e["notes"]:
                    e["notes"].append(note)
                if b not in e["bills"]:
                    e["bills"].append(b)
    return dict(sorted(found.items(), key=lambda x: (-x[1]["count"], x[0])))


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
    session = sys.argv[sys.argv.index("--session") + 1] if "--session" in sys.argv else None
    try:
        r = run(st, sys.argv[sys.argv.index("--repo") + 1], out, rehash_sample=sample, session=session)
    except ValueError as e:  # e.g. a repo with several sessions and neither --session nor the run's stats
        sys.exit(f"{st}: {e}")
    json.dump(r, open(f"{out}/{st}.checks.json", "w"), indent=1)
    print(summary(r))
    sys.exit(0 if r["ok"] else 1)
