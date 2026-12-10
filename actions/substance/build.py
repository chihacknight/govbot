"""Build each bill's substance.jsonl for one state's session.

substance.jsonl: what the bill says, split into its parts (titles, summaries, statutes, fiscal notes,
text, and later the topics found in them), one line per part, each saying where it came from and how
far to trust it, or why we don't have it. Line format: schemas/govbot.substance.schema.json.

Reads a data repo as it is today (files/ on main, *_extracted.txt with a govbot header), the source map
(which sources each state publishes) and states.json (which field / document / block of text counts as
which source). Writes one substance.jsonl per bill under <out>/<st>/<session>/<bill>/, plus
<out>/<st>.stats.json. Read-only on the repo.

usage: python3 -I build.py <st> --repo <data repo> --out <dir> [--originals-on main|files]
                           [--raw <raw scrape repos>] [--limit N]
  --originals-on: the branch of the repo that holds the originals the lines point to (default main;
                  'files' once the lean layout has moved them there).
"""
import csv, hashlib, json, os, re, subprocess, sys, collections, datetime

HERE = os.path.dirname(os.path.abspath(__file__))  # states.json and source_map.csv live beside this file


def arg(name, default=None):
    return sys.argv[sys.argv.index(name) + 1] if name in sys.argv else default


REPO = arg("--repo")  # the data repo to read
OUT = arg("--out")  # where the per-bill files go
RAW = arg("--raw")  # the raw scrape repos (only for a state with an earlier_scrape setting)
ORIGINALS_ON = arg("--originals-on", "main")
if ORIGINALS_ON not in ("main", "files"):
    sys.exit("--originals-on must be main or files")


def made_by():
    """'govbot substance builder <commit>': the govbot commit this program was run from, so a line can
    be traced to the code that wrote it; '+local changes' when this folder has uncommitted edits."""
    git = ["git", "-C", HERE]
    commit = subprocess.run(git + ["rev-parse", "--short=12", "HEAD"], capture_output=True, text=True).stdout.strip()
    dirty = subprocess.run(git + ["status", "--porcelain", "--", "."], capture_output=True, text=True).stdout.strip()
    return f"govbot substance builder {commit or 'unknown commit'}" + (" +local changes" if dirty else "")


MADE_BY = made_by()
SOURCES = ["state_title", "state_tags", "state_statutes", "state_summary", "sponsor_statement",
           "fiscal_note", "committee_report", "state_text", "pdf_text", "amendment_text", "amendment_summary"]
TEXT_SOURCES = {"state_text", "pdf_text", "amendment_text"}

CAVEATS = {
    "from_pdf": "Read from a PDF with pdftotext. Page headers, line numbers and hyphenation can be mixed into the words, tables can be scrambled, and formatting (bold, struck-through) is lost. Check the original before quoting it.",
    "deleted_words_unmarked": "The original marks words the bill deletes (struck through) and adds (underlined). This plain text keeps the deleted words with no marking, so deleted and new words look the same. Read the original to tell them apart.",
    "words_run_together": "Many words run together because the spaces were lost when the text was read from the PDF (e.g. 'Thisbillprohibits'). Searching for a phrase may miss it.",
    "little_text": "Very little text was found (under 200 characters). The original may be a scan, a cover page or a placeholder.",
    "garbled_characters": "Some characters are garbled (e.g. 'â€™' for an apostrophe) by an old govbot download bug, fixed 2026-11-29 (PR #339). The original will be downloaded again.",
    "cut_by_rule": "Cut out of the bill text by a fixed pattern (see 'state_note'). If the state changes its layout the cut can come out wrong or empty.",
    "from_earlier_scrape": "Copied from an earlier OpenStates scrape, because the current scraper no longer collects it. It is the state's text as of that date.",
    "kept_as_printed": "Kept exactly as printed. Illinois prints some entries with no space between them (e.g. '5-103065 ILCS' is '5-1030' followed by '65 ILCS'), so one entry can hold two cites. The state's bill XML lists them separately (not collected yet).",
    "state_mislabels": "OpenStates stores this under a field whose name suggests something else; see 'state_note'.",
}


def safe_filename(url, note, ext):
    """Same as actions/extract/utils/text_extraction.py create_safe_filename."""
    fn = url.split("/")[-1]
    if not fn or "." not in fn:
        fn = f"bill_content.{ext}"
    v = re.sub(r"[^\w\s-]", "", note).strip()
    v = re.sub(r"[-\s]+", "_", v)
    if v:
        name, e = fn.rsplit(".", 1)
        fn = f"{name}_{v}.{e}"
    return fn


def text_name(fn, ext):
    if fn.endswith(f".{ext}"):
        return fn.replace(f".{ext}", "_extracted.txt")
    if fn.endswith(f".{ext.upper()}"):
        return fn.replace(f".{ext.upper()}", "_extracted.txt")
    return fn.rsplit(".", 1)[0] + "_extracted.txt"


def kind_of(media_type):
    m = (media_type or "").lower()
    return "xml" if "xml" in m else "html" if "html" in m else "pdf" if "pdf" in m else None


def read_extracted(path):
    """Split our *_extracted.txt into (header dict, the bill's own words)."""
    raw = open(path, encoding="utf-8", errors="replace").read()
    head, sep, body = raw.partition("=" * 80)
    if not sep:
        return {}, raw
    h = {"visual_markup": "Visual Markup Detected: true" in head}
    return h, body.lstrip("\n")


def quality(text, read_from, header, original_bytes):
    c = []
    if read_from == "pdf":
        c.append("from_pdf")
        if header.get("visual_markup"):
            c.append("deleted_words_unmarked")
    elif original_bytes is not None:
        low = original_bytes[:5_000_000].lower()
        if any(m in low for m in (b"<strike", b"<s>", b"<del", b'changed="deleted"', b"line-through")):
            c.append("deleted_words_unmarked")
    words = re.findall(r"[A-Za-z]+", text)
    if words and sum(len(w) >= 25 for w in words) / len(words) > 0.01:
        c.append("words_run_together")
    if len(text.strip()) < 200:
        c.append("little_text")
    if "â€" in text or "Ã©" in text or "ï»¿" in text:
        c.append("garbled_characters")
    return c


def caveat_list(codes):
    return [{"code": k, "says": CAVEATS[k]} for k in dict.fromkeys(codes)]


def line(bill, source, row, **kw):
    """Every key always present, so every state and bill reads the same way."""
    d = {"bill": bill, "id": None, "source": source, "status": None, "label": None, "version": None,
         "date": None, "written_by": (row or {}).get("written_by") or None,
         "published_as": [x.strip() for x in ((row or {}).get("read_from") or "").replace(",", ";").split(";")
                          if x.strip() and x.strip() != "n/a"],
         "read_from": None, "how": None, "text": None, "items": None, "original": None, "link": None,
         "caveats": [], "state_note": None, "where_to_get_it": None, "made_by": MADE_BY}
    for k, v in kw.items():
        d[k] = v
    if isinstance(d["caveats"], list) and d["caveats"] and isinstance(d["caveats"][0], str):
        d["caveats"] = caveat_list(d["caveats"])
    return d


def status_line(bill, source, row, looked=False):
    """No bill-level evidence for this source: say why, from the source map.
    looked: this program checked this bill for it (a field or a block of text), so absence is the bill's."""
    ex = (row.get("exists") or "").lower()
    coll = (row.get("collected_now") or "").lower()
    if ex == "no":
        st = "not_published"
    elif ex != "yes":
        st = "unsure"
    elif (row.get("read_from") or "").strip().lower() in ("", "n/a"):
        st = "not_online"
    elif coll == "stopped":
        st = "stopped"
    elif coll == "pdf_link_only" and source != "pdf_text":
        st = "not_collected"
    elif coll == "partly" and (row.get("coverage") or "").lower().startswith("every"):
        st = "not_collected"  # the state has it for every bill; we collect it for some
    elif coll in ("yes", "partly", "pdf_link_only"):
        st = "none_for_this_bill"
    else:
        st = "not_collected"
    if looked and st == "not_collected":
        st = "none_for_this_bill"
    note = row.get("state_quirk") or None
    if st == "none_for_this_bill" and row.get("coverage"):
        note = f"Published for: {row['coverage']}." + (f" {note}" if note else "")
    return line(bill, source, row, id=f"{source}:status", status=st, state_note=note,
                where_to_get_it=(row.get("best_source") or None) if st in ("not_collected", "stopped", "unsure") else None)


def first_match(rules, note):
    for r in rules:
        if re.search(r["match"], note or ""):
            return r
    return None


def load_earlier(cfg):
    """{identifier without spaces: [abstract dicts]} from one raw scrape commit."""
    e = cfg.get("earlier_scrape")
    if not e:
        return {}
    repo = f"{RAW}/{e['raw_repo']}"
    st = e["raw_repo"].split("-")[0]
    names = subprocess.run(["git", "-C", repo, "ls-tree", "--name-only", e["commit"], f"_data/{st}/"],
                           capture_output=True, text=True, check=True).stdout.split()
    names = [n for n in names if os.path.basename(n).startswith("bill_")]
    p = subprocess.Popen(["git", "-C", repo, "cat-file", "--batch"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    out = {}
    for n in names:
        p.stdin.write(f"{e['commit']}:{n}\n".encode()); p.stdin.flush()
        hdr = p.stdout.readline().split()
        data = p.stdout.read(int(hdr[2])); p.stdout.read(1)
        d = json.loads(data)
        vals = d.get(e["field"]) or []
        if vals:
            out[d["identifier"].replace(" ", "")] = vals
    p.stdin.close(); p.wait()
    return out


def build_bill(st, cfg, rows, bill_dir, rel_dir, bill_key, earlier, stats):
    md = json.load(open(f"{bill_dir}/metadata.json"))
    files = f"{bill_dir}/files"
    have_src = collections.defaultdict(list)
    fields = cfg.get("fields", {})

    def add(l):
        have_src[l["source"]].append(l)

    # 1. Small items copied from metadata.json fields, labelled per state.
    seen_titles = set()
    for fname in ("title", "other_titles", "subject", "abstracts", "citations"):
        spec = fields.get(fname)
        val = md.get(fname)
        if not spec or not val:
            continue
        if fname == "title":
            s = spec["source"]
            seen_titles.add(val.strip())
            add(line(bill_key, s, rows[s], id=f"{s}:title", status="have", label=spec["label"], read_from="data",
                     how="copied", text=val, state_note=spec.get("note")))
        elif fname == "other_titles":
            for i, t in enumerate(val):
                s = spec["source"]
                if t.get("title", "").strip() in seen_titles:
                    continue
                seen_titles.add(t["title"].strip())
                add(line(bill_key, s, rows[s], id=f"{s}:other_titles:{i}", status="have", label=spec["label"],
                         read_from="data", how="copied", text=t["title"]))
        elif fname == "subject":
            s = spec["source"]
            add(line(bill_key, s, rows[s], id=f"{s}:subject", status="have", label=spec["label"], read_from="data",
                     how="copied", items=list(val)))
        elif fname == "abstracts":
            for i, a in enumerate(val):
                sp = spec.get("by_note", {}).get(a.get("note", ""), spec) if "by_note" in spec else spec
                if "source" not in sp:
                    continue
                s = sp["source"]
                if sp.get("skip_if_same_as") and a.get("abstract", "").strip() in seen_titles:
                    continue
                cav = ["state_mislabels"] if s != "state_summary" else []
                add(line(bill_key, s, rows[s], id=f"{s}:abstracts:{i}", status="have", label=sp["label"],
                         read_from="data", how="copied", text=a.get("abstract"), caveats=cav,
                         state_note=("OpenStates field 'abstracts' (note '%s')" % a.get("note", "")) if cav else None))

    # 2. Versions: the text we extracted, pointing at the original.
    texts_for_cut = []
    for vi, v in enumerate(md.get("versions") or []):
        note = v.get("note", "")
        rule = first_match(cfg.get("version_sources", []), note)
        if rule and rule.get("skip"):
            continue
        found = None
        for pref in ("xml", "html", "pdf"):
            for lk in v.get("links") or []:
                if kind_of(lk.get("media_type")) == pref:
                    fn = safe_filename(lk["url"], note, pref)
                    for sub in ("", "documents/"):
                        if os.path.exists(f"{files}/{sub}{fn}") and os.path.exists(f"{files}/{sub}{text_name(fn, pref)}"):
                            found = (lk, pref, sub + fn, sub + text_name(fn, pref))
                            break
                    if found:
                        break
            if found:
                break
        if not found:
            lk = (v.get("links") or [{}])[0]
            s = rule["source"] if rule else ("state_text" if kind_of(lk.get("media_type")) in ("xml", "html") else "pdf_text")
            add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", label=note, version=note,
                     date=v.get("date") or None, link=lk.get("url"),
                     where_to_get_it="the link; govbot's extract step hasn't saved this version"))
            continue
        lk, kind, fn, tn = found
        s = rule["source"] if rule else ("pdf_text" if kind == "pdf" else "state_text")
        ob = open(f"{files}/{fn}", "rb").read()
        sha = hashlib.sha256(ob).hexdigest()
        header, text = read_extracted(f"{files}/{tn}")
        cav = quality(text, kind, header, ob if kind != "pdf" else None)
        if s == "amendment_text":  # amendments are often one line ("Page 2-line 4 Delete entirely.")
            cav = [c for c in cav if c != "little_text"]
        others = [{"media_type": x.get("media_type"), "url": x.get("url")} for x in v.get("links") or [] if x is not lk]
        tn_note = cfg.get("text_notes", {}).get(kind)
        add(line(bill_key, s, rows[s], id=f"{s}:sha256:{sha}", status="have", label=note, version=note,
                 date=v.get("date") or None, read_from=kind, how="extracted", text=text,
                 original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha, "bytes": len(ob),
                           "media_type": lk.get("media_type"), "source_url": lk.get("url"), "other_formats": others},
                 caveats=cav, state_note=tn_note))
        texts_for_cut.append((note, kind, text, cav, sha))
        for rule2 in cfg.get("items_from_original", []):
            if kind != rule2["kind"]:
                continue
            got = sorted(set(m.decode("utf-8", "replace") for m in re.findall(rule2["regex"].encode(), ob)))
            if got:
                s2 = rule2["source"]
                add(line(bill_key, s2, rows[s2], id=f"{s2}:original:{sha}", status="have", label=rule2["label"], version=note,
                         read_from=kind, how="extracted", items=got, state_note=rule2.get("note"),
                         original={"branch": ORIGINALS_ON, "path": f"{rel_dir}/files/{fn}", "sha256": sha}))

    # 3. Documents: we hold the state's link only (extract never downloads documents today).
    for di, d in enumerate(md.get("documents") or []):
        rule = first_match(cfg.get("document_sources", []), d.get("note", ""))
        if not rule or rule.get("skip"):
            stats["documents_unmapped"][d.get("note", "")[:40]] += 1
            continue
        lk = (d.get("links") or [{}])[0]
        s = rule["source"]
        kind = kind_of(lk.get("media_type"))
        add(line(bill_key, s, rows[s], id=f"{s}:url:{lk.get('url')}", status="link_only", label=d.get("note"),
                 date=d.get("date") or None, link=lk.get("url"), written_by=rule.get("written_by") or rows[s].get("written_by") or None,
                 state_note=rule.get("label_note"),
                 where_to_get_it=f"the link ({kind or lk.get('media_type') or 'unknown format'}); govbot doesn't download documents yet"))
        for inside in cfg.get("also_inside", []):
            if re.search(inside["document_match"], d.get("note", "")):
                s2 = inside["source"]
                add(line(bill_key, s2, rows[s2], id=f"{s2}:url:{lk.get('url')}", status="link_only", label=inside["label"],
                         link=lk.get("url"), state_note=f"inside the document '{d.get('note')}'",
                         where_to_get_it="that section of the linked document; not cut out yet"))

    # 4. Blocks cut out of the bill text by a fixed pattern.
    for rule in cfg.get("cut_from_text", []):
        for note, kind, text, cav, sha in texts_for_cut:
            if not re.search(rule["versions"], note):
                continue
            # Three plain searches (start marker, end marker, optional split), never one big lazy
            # pattern: that was quadratic on a text lacking the end marker (IL HB5663 hung the first run).
            a = re.search(rule["start"], text)
            e = re.compile(rule["end"], re.M).search(text, a.end()) if a else None
            if not a or not e:
                stats["cut_absent"][rule["source"]] += 1
                continue
            block, cite = text[a.end():e.start()], ""
            if rule.get("split"):
                parts = re.split(rule["split"], block.strip(), maxsplit=1)
                if len(parts) == 2:
                    cite, block = parts
            if not block.strip():
                stats["cut_absent"][rule["source"]] += 1
                continue
            body = block.strip()
            s = rule["source"]
            norm = re.sub(r"\s+", "", body)
            dup = next((l for l in have_src[s] if l["how"] == "cut_from_text" and re.sub(r"\s+", "", l["text"] or "") == norm), None)
            if dup:  # same block printed again in a later version: one line, naming every version
                dup["state_note"] += f"; the same text is printed in the '{note}' version"
                continue
            keep = [c for c in cav if c in ("from_pdf", "words_run_together", "garbled_characters")]
            add(line(bill_key, s, rows[s], id=f"{s}:cut:{sha}", status="have", label=rule["label"], version=note,
                     read_from=kind, how="cut_from_text", text=body, caveats=keep + ["cut_by_rule"],
                     state_note=f"cut from the '{note}' text: from {rule['start']!r} to {rule['end']!r}" + (f", the statute cite before {rule['split']!r} kept apart" if rule.get("split") else "")))
            stats["cut_ok"][s] += 1
            cite = cite.strip()
            if rule.get("items_source") and cite:
                s2 = rule["items_source"]
                if not re.search(rule.get("items_skip", "^$"), cite):
                    add(line(bill_key, s2, rows[s2], id=f"{s2}:cut:{sha}", status="have", label="statutes cited with the synopsis",
                             version=note, read_from=kind, how="cut_from_text",
                             items=[x.strip() for x in re.split(r"\s{2,}", cite) if x.strip()],
                             caveats=["cut_by_rule"] + ([rule["items_caveat"]] if rule.get("items_caveat") else []), state_note="the statute cite printed before the synopsis; a long list is only in the bill's index ('See Index'), not cut"))

    # 5. A field the scraper no longer collects, from an earlier scrape (only when nothing else has it).
    e = cfg.get("earlier_scrape")
    if e:
        old = earlier.get(md.get("identifier", "").replace(" ", "")) or earlier.get(os.path.basename(bill_dir))
        s = e["source"]
        if old:
            cut = [l for l in have_src[s] if l["how"] == "cut_from_text"]
            if cut:
                a = re.sub(r"\s+", " ", old[0].get("abstract", "")).strip()
                b = re.sub(r"\s+", " ", cut[0]["text"]).strip()
                stats["earlier_vs_cut"]["same" if a == b else "differ"] += 1
                if a != b and len(stats["earlier_vs_cut_examples"]) < 5:
                    stats["earlier_vs_cut_examples"].append({"bill": bill_key, "earlier": a[:300], "cut": b[:300]})
            else:
                for i, a in enumerate(old):
                    add(line(bill_key, s, rows[s], id=f"{s}:earlier:{i}", status="have", label=e["label"],
                             read_from="data", how="earlier_scrape", text=a.get("abstract"), caveats=["from_earlier_scrape"],
                             state_note=f"OpenStates scrape of {e['date']} (raw commit {e['commit']}). {e['why']}"))

    looked = {r["source"] for r in cfg.get("cut_from_text", []) if texts_for_cut}
    looked |= {sp.get("source") for sp in fields.values() if isinstance(sp, dict)}

    # 6. One line per source: the evidence lines, or a status line saying why there are none.
    out = []
    for s in SOURCES:
        if have_src[s]:
            out.extend(have_src[s])
        elif s == "pdf_text" and have_src["state_text"]:
            out.append(line(bill_key, s, rows[s], id=f"{s}:status", status="not_needed",
                            state_note="Each version's text was read from a machine-readable copy (see the state_text lines); the PDF links are in their original.other_formats."))
        elif s == "state_text" and have_src["pdf_text"] and (rows[s].get("exists") or "").lower() != "yes":
            out.append(status_line(bill_key, s, rows[s]))
        else:
            out.append(status_line(bill_key, s, rows[s], looked=s in looked))
    return out


def main():
    st = sys.argv[1]
    limit = int(sys.argv[sys.argv.index("--limit") + 1]) if "--limit" in sys.argv else None
    cfg = json.load(open(f"{HERE}/states.json"))[st]
    rows = {r["source"]: r for r in csv.DictReader(open(f"{HERE}/source_map.csv", encoding="utf-8")) if r["state"] == st}
    sess = cfg["session"]
    rel_base = f"country:us/state:{st}/sessions/{sess}/bills"
    bills_dir = f"{REPO}/{rel_base}"
    earlier = load_earlier(cfg)
    stats = {"state": st, "session": sess, "bills": 0, "lines": 0, "bytes": 0, "text_bytes": 0,
             "status": collections.defaultdict(collections.Counter), "how": collections.Counter(),
             "caveats": collections.Counter(), "cut_ok": collections.Counter(), "cut_absent": collections.Counter(),
             "documents_unmapped": collections.Counter(), "earlier_vs_cut": collections.Counter(),
             "earlier_vs_cut_examples": [], "earlier_bills": len(earlier), "max_bill_bytes": [0, None]}
    names = sorted(os.listdir(bills_dir))
    if limit:  # spread the sample across the session, not the first N folders
        names = names[::max(1, len(names) // limit)][:limit]
    for b in names:
        bd = f"{bills_dir}/{b}"
        if not os.path.exists(f"{bd}/metadata.json"):
            continue
        key = f"{st}~{sess}~{b}"
        lines = build_bill(st, cfg, rows, bd, f"{rel_base}/{b}", key, earlier, stats)
        od = f"{OUT}/{st}/{sess}/{b}"
        os.makedirs(od, exist_ok=True)
        blob = "".join(json.dumps(l, ensure_ascii=False) + "\n" for l in lines).encode()
        open(f"{od}/substance.jsonl", "wb").write(blob)
        stats["bills"] += 1; stats["lines"] += len(lines); stats["bytes"] += len(blob)
        if len(blob) > stats["max_bill_bytes"][0]:
            stats["max_bill_bytes"] = [len(blob), key]
        for l in lines:
            stats["status"][l["source"]][l["status"]] += 1
            if l["how"]:
                stats["how"][f"{l['source']}:{l['how']}"] += 1
            for c in l["caveats"]:
                stats["caveats"][f"{l['source']}:{c['code']}"] += 1
            if l["text"]:
                stats["text_bytes"] += len(l["text"].encode())
    stats["made_at"] = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds")
    json.dump(stats, open(f"{OUT}/{st}.stats.json", "w"), indent=1, default=dict)
    print(st, stats["bills"], "bills", stats["lines"], "lines", round(stats["bytes"] / 1e6, 1), "MB")


if __name__ == "__main__":
    main()
