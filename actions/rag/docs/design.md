# govbot-rag: hybrid search over legislative text

Status: Phases 0–6 built and measured against the real corpus: BM25, an eval harness,
dense (meaning-based) search, and hybrid search fusing the two. One eval gold set (Gold B)
awaits label review. Phase 7
(fusing the two rankings, and scaling to all 56 jurisdictions) are designed, not yet built. This document describes the whole feature — what exists and what's next.

## 1. Problem

govbot turns legislative data into git repos anyone can clone, and PR #122 ("Govbot MCP
MVP") made that queryable from Claude Desktop — but only over metadata. Verified in
`actions/govbot/src/selectors.rs::ocd_files_select_default`: the text govbot embeds and
tags is built from **title, subjects, abstracts, session, organization, and action
descriptions only**. It never opens a bill's actual body. `govbot query --text` is a
whole-word AND filter over that same metadata, with no ranking.

The bill bodies are on disk, though — every scraped PDF/HTML/XML has a sibling
`*_extracted.txt` (Wyoming alone has 1,291 of them) — nothing reads them. The PR's own
author measured the consequence: an embedding built from titles alone "barely separates
on-topic from off-topic" — a rent bill scored 0.606 against an unrelated drinking-age
bill's 0.596.

`actions/rag/` closes that gap: a Go CLI that indexes what bills actually *say* and
serves ranked, cited passages, addressing open issue #31 ("Extract full bill text from
PDFs for RAG"). A future MCP server (issue #25, out of scope here) can shell out to it,
preserving PR #122's principle — the server owns no index and no data model, so anything
Claude says is reproducible from a terminal.

## 2. Goals and non-goals

**Goals**
- Hybrid retrieval: exact-term (BM25) and meaning-based (dense embeddings) search, fused
  by rank (Reciprocal Rank Fusion) — each covers the other's blind spot (identifiers and
  proper nouns for BM25; paraphrase for dense).
- Every result carries a citation checkable from a terminal: repository, commit, path.
- $0, local, no API key — matches govbot's existing embedding stack and ethos.
- Every stage individually verifiable, with real measured numbers, not estimates.

**Non-goals**
- Not a hosted, multi-tenant search service — this runs on one person's machine, over
  the jurisdictions they've cloned.
- Not a rewrite of govbot's existing tagging/coverage tooling — this is a new,
  independent CLI, not a replacement for anything in `actions/govbot/`.
- Not a Go MCP server (issue #25) — a separate, later effort this CLI is designed to
  support.

## 3. Architecture

Two pipelines, running at different times, for different reasons — build time is a
batch job (minutes are fine); query time runs per question (must be fast):

```
BUILD TIME  (govbot-rag index, run once per jurisdiction)

  govbot_data/   WALK      CLEAN       CHUNK        EMBED       INDEX
  (raw files) → pick the → strip PDF → cut into  → turn text → write to
               authori-    line-nos,    labeled,     into a      disk:
               tative      furniture,   overlapping  vector      postings
               version     rejoin       windows      (Phase 5)   (BM25) +
               per bill    paragraphs                            vectors (Phase 5)

QUERY TIME  (govbot-rag search, run fresh per question)

  "can my landlord   →  BM25  ─┐
   raise my rent?"      dense ─┴→  RRF  →  top N  →  cited, ranked
                       (Phase 5)  (Phase 6)           JSON result
```

Package layout (`actions/rag/`):

```
cmd/govbot-rag/        CLI: index | search | eval
internal/corpus/       discover bills, resolve versions, clean text, resolve commits
internal/chunk/        section-aware windowing
internal/tokenize/     the one text→term boundary, shared by index and search
internal/index/        hand-written inverted index (BM25 half); exact vector store (Phase 5)
internal/search/       BM25 scoring, identifier lookup, RRF (Phase 6), citation assembly
internal/embed/        embedding model interface (Phase 5)
internal/eval/         recall/MRR/nDCG harness (Phase 4)
```

## 4. Design decisions

### 4.1 Document unit: one authoritative version per bill

A bill folder holds many files — Wyoming's `HB0002` has an Introduced and an Enrolled
version plus 7 amendment files. Indexing all of them naively returns **failed
amendments as if they were law**, and fills a result page with near-duplicates of one
bill.

`corpus.Bill.Authoritative()` picks one: `Enrolled` > `Engrossed` > `Introduced`,
ranked from each version's own `Source: versions - <note>` header (not the filename,
which differs unpredictably by jurisdiction — Wyoming embeds the note in the filename,
Illinois uses a fixed `bill_content_` stem, Congress uses its own bill-slug scheme).
Amendments are classified by the same note (`"House Amendment 001"` etc. — no separate
schema field marks them) and excluded by default.

### 4.2 Cleaning: required, not polish

Raw extracted text carries real damage from PDF-to-text conversion. Wyoming's HB0002:

```
2026 STATE OF WYOMING 26LSO-0191        <- page header, repeats every page
 1 AN ACT relating to city, county,     <- PDF line number, resets each page
 2 requiring local government
 2 HB0002                               <- page footer
```

`corpus.Clean()` strips line-number prefixes (detected generically — a per-document
fraction of lines matching the pattern, not a per-jurisdiction rule), strips repeated
headers/footers (verbatim repetition, and digit-normalized *templates* for a footer
whose page number varies but surrounding text doesn't), then rejoins the resulting
hard-wrapped lines into flowing paragraphs. Three real bugs were found and fixed by
testing against actual output rather than trusting the design: a multi-line Official
Title swallowing the next header field; a page-transition blank line splitting one
sentence into two; a bare footer digit gluing onto a sentence's end.

**Known limitation, deliberately deferred**: Illinois's drafting-office footer
(`"HB0002- 2 -LRB104 03384 SPS 13406 b"`, page number embedded mid-string) is present in
~97% of sampled IL bills and evades both line- and sentence-level detection, because
Illinois's HTML extraction produces almost no real line breaks — every repeat sits
inside one continuous line, and the footer doesn't end at a sentence boundary either
(verified: it glues directly onto the next word, sometimes mid-word). A real fix needs a
different technique — anchor on the drafting-code's shape (`[A-Z]{2,6}\d{2,6}`, generic,
not Illinois-specific) and remove a fixed-width window around each occurrence. Measured
impact is index noise (rare tokens like `lrb104` nobody would type as a query), not the
false-positive class of bug identifier lookup below addresses — deferred pending
evidence from the Phase 4 eval harness that it actually matters.

### 4.3 Chunking: section-aware windows

Two reasons to chunk: the embedding model truncates at 256 tokens, and one vector for a
whole multi-topic bill lands at the average of its topics, matching none of them.
`chunk.Split()` windows at **110 words with 22 words (20%) of overlap**, splitting at
section boundaries so a chunk never mixes two sections — verified with overlap disabled
across a section boundary and enabled within one.

**The size was measured, not assumed, and the first guess was wrong.** The original
target was 180 words, on an assumed ~1.3 tokens per word. Measured against the real model
(all-MiniLM-L6-v2 via Ollama, 256-token input limit) on real chunks with their identity
header: at 180 words, **21% of chunks exceeded the limit** (legal text runs well over 1.3
tokens/word: numbers, citations, glued line numbers), at 140 words 2.6%, at 110 words 1.4%.
Anything over the limit has its tail silently dropped from its vector. BM25 quality was
measured at both sizes and did not change (Gold A topic recall 0.319 vs 0.317; identifier
and title flat), so the smaller size costs nothing there; it costs 41% more chunks. The
remaining ~1% are pathological (very long titles, glued digits), so embedding must still
handle overflow explicitly and count it.

**A bug that hid the overlap for the whole build.** `DefaultOverlapWords` existed, and this
section claimed "~20% overlap", but the default was never applied: `index.Build` passed the
zero-value `Options{}`, and `withDefaults` fills in a missing *target* while leaving an
overlap of 0 as "none" (tests legitimately ask for none). So every index built before this
fix, and every number in the first committed baseline, had **no overlap at all**. It was
found by accident while adding a chunk-size flag. `chunk.DefaultOptions()` now states the
defaults explicitly and `Build` uses it for unset options; a test covers both. Measured
effect of the overlap alone (180 words, none vs 35): +5% chunks and no significant change
in any BM25 metric on the current gold sets.

Section headings are detected **anywhere in a paragraph**, not just at its start —
needed because Illinois/Congress extraction doesn't produce Wyoming's PDF-page-shaped
paragraph breaks; a real Illinois bill's entire body can be one ~7-line blob with a
heading sitting mid-line. Congress's own convention (`"SEC. 10101. REPEAL OF..."`, not
the spelled-out word "Section") is matched separately, disambiguated from an inline
cross-reference by requiring the following word be entirely uppercase — a real
heading's title, not a normal sentence's capitalized first letter.

Every chunk carries an identity header (`HB0002 · Fast Track Permits Act · WY 2026 ·
§16-13-102`) so it makes sense retrieved alone, and a separate `Body` (no header) for
scoring — otherwise every chunk from one bill would score artificially high on that
bill's own title words.

*Performance note*: the first working implementation of mid-paragraph heading detection
rescanned a shrinking tail on every match, measured at 4m37s over the full corpus (~17x
regression). Replaced with a single upfront pass per paragraph (find every heading
position, then cut), measured at 24s.

### 4.4 Lexical index: hand-written, not a search library

`internal/index` is a `map[string][]Posting{DocID, TermFreq}` plus corpus-wide stats
(`N`, `AvgDocLen`), persisted with `encoding/gob`. Deliberately not built on Bleve or any
search library for this half: Bleve's own `Search()` computes its own relevance score
internally, which would make "hand-written BM25" not actually true in the one place it's
claimed. Verified there's a lower-level escape hatch (`Index.Advanced()` exposes raw
term/document frequency for custom scoring), but wiring a custom tokenizer through that
path is real complexity avoidable at this scale — about a million chunks and 369,062 terms
(il+usa+wy+ca) fit comfortably in memory. Revisit if Phase 7's full-56-jurisdiction corpus doesn't.

### 4.5 BM25, by hand

```
score(D,Q) = Σ IDF(q) · f(q,D)·(k1+1) / (f(q,D) + k1·(1 - b + b·|D|/avgdl))
IDF(q)     = ln((N - df(q) + 0.5) / (df(q) + 0.5) + 1)      [smoothed: never negative]
```

`k1=1.2` (term-frequency saturation), `b=0.75` (length normalization) — the conventional
defaults, exposed as parameters for later tuning. Unit-tested against a hand-computed
3-document toy corpus with the formula written out independently in the test, not
derived from the implementation — catches a wrong parenthesization or transposed
constant that a golden-output-only test would miss.

### 4.6 Identifier lookup and bill identity

A real design point found by testing end to end, not assumed up front. Searching
`"HB0002"` originally returned Illinois's `HB2` instead of Wyoming's real `HB0002`, for
two compounding reasons:

- Wyoming's own bill ID gets correctly **stripped from its own text** by cleaning (§4.2)
  as repeated page furniture — a well-cleaned bill's ID often isn't in its own body text
  at all, which is *correct*, since keeping it would inflate that bill's own term
  frequency.
- Illinois's HB2 coincidentally contains the literal string `"HB0002"` in its own
  ILGA.GOV page title (that jurisdiction's own zero-padding convention, unrelated to
  Wyoming's real bill).

`search.matchByIdentifier` checks for an exact (case/whitespace-insensitive, never
zero-padding-insensitive — `HB2` and `HB0002` are genuinely different bills from
different states) match against `Doc.BillID` before BM25 runs, returning every chunk of
that bill directly. This mirrors govbot's own existing CLI, where `--identifier` is
already a separate field match from `--text` free-text search.

**Amendment: an identity document per bill, and matching an id embedded in a sentence.**
Two gaps remained after the above, found and measured, not assumed:

1. **Bill identity wasn't searchable at all.** A bill's id, title, jurisdiction, and
   session never appeared in the index — only chunk bodies did — so a query like
   `"Fast Track Permits Act"` had to rely on the body happening to restate its own title.
   Fix: `internal/index/build.go` now indexes one extra, short **identity document** per
   bill (`Doc.Kind = KindIdentity`), built from the same `chunk.Identity.Header()` a
   chunk's own display header uses — not the header folded into every chunk, which was
   considered and rejected: repeating it per chunk would multiply a title term's document
   frequency by that bill's chunk count (up to 1,796× for the corpus's largest bill),
   distorting BM25's IDF for every other bill, and would let one bill's chunks fill every
   result slot on a title match. A single short document lets BM25's own length
   normalization do the work instead: a 7-word identity doc naturally outscores a
   95-word passage that merely mentions the same term once.
2. **The identifier path only fired on an exact whole-query match.** `"show me HB0002"`
   normalized to `"showmehb0002"`, matched no bill, and fell through to BM25 — which
   could then return the same Illinois/Wyoming collision as above. Fix:
   `extractIdentifierCandidates` scans the query for an id-shaped substring (1-8 letters,
   optional space, 1-6 digits), and only treats a candidate as an identifier if it actually
   matches a bill in the index — otherwise the query falls through to BM25 as normal, so
   `"chapter 13 bankruptcy"` is never hijacked. The existence check is the protection, not
   the shape: an earlier version capped the letters at 4 to keep ordinary words out, which
   silently missed real federal types (`HJRES`, `SCONRES`) and was found only because the
   eval failed on exactly those two queries.

**Measured, on a real 3-way before/identity-only/both comparison** (300 self-labeling
queries each over the il+usa+wy corpus, `k=10`; the builds were produced by stashing the
changed files, since nothing had been committed yet):

| | identifier recall@10 / MRR / nDCG@10 | title recall@10 / MRR / nDCG@10 |
|---|---|---|
| before | 0.6617 / 0.5684 / 0.5898 | 0.8867 / 0.7754 / 0.8030 |
| identity doc only | 0.9567 / 0.9428 / 0.9373 | 0.9933 / 0.9798 / 0.9832 |
| both changes | **1.0000 / 1.0000 / 1.0000** | 0.9933 / 0.9798 / 0.9832 |

Title numbers don't move between the last two rows — expected, since a title is never
id-shaped, so query-side extraction never touches it; all of that improvement comes from
the identity doc alone. For identifiers, the identity doc alone gets most of the way
there (BM25 ranking favors the short document); query extraction closes the rest. Note
the identifier row measures that a bill can be found by its own id, which is close to
true by construction once extraction works — it is a regression test, not evidence of
search quality. Also measured: `AvgDocLen` moved from 94.8 to 90.1 words (the ~30,674 new
short documents pull the corpus average down), distinct terms rose from 339,070 to
343,589, index size rose 2.6%.

**Corrections to an earlier version of this section.** The first published numbers
(identifier MRR 0.9817, recall 1.0000) came from a flawed gold set and a flawed
extractor, and were wrong in both directions:

1. *The seeder claimed a bill's id has exactly one correct answer.* False: identifiers
   are not unique across jurisdictions (1,447 are shared, and matching ignores whitespace,
   so `HR1019` and federal `HR 1019` are one id). `SeedIdentifierQueries` now labels every
   bill bearing the id, and a test covers it. This had deflated MRR.
2. *The extractor's 4-letter cap missed `HJRES` and `SCONRES`.* This had inflated the
   "recall 1.0" claim only because the sample happened to omit them; a fresh sample
   exposed it.
3. *Identifier mode hid all but one bill when an id was shared.* California's `SB105` has
   797 chunks and Illinois's 33, and in document order the first Illinois chunk was result
   797, so any limit below that (a default `--limit 20`, or the eval's 500-chunk window)
   never revealed the second bill. Chunks of bills sharing an id are now interleaved.
   This was a product bug, not only an eval artifact.

Each was found by a number that looked too clean or a query that failed, then traced to a
specific bill, not by a passing test.

A bug surfaced only by inspecting real output, not by a test: `matchByIdentifier`
matches on `Doc.BillID`, which the new identity document also carries, so once a bill
was found by id its own identity document came back mixed in among its real content
chunks. Fixed by excluding `KindIdentity` docs from `matchByIdentifier`'s results —
once a bill is identified, the caller gets its actual text, not the marker used to find
it.

**Known limitation, not built:** identifier mode returns a bill's chunks in document
order, ignoring any other words in the query — `"what does HB2 say about schools"`
returns all of HB2's chunks, not ranked by "schools". `matchByIdentifier` also remains
an O(n) linear scan over every doc (measured ~20ms average on the full corpus).

### 4.7 Reciprocal Rank Fusion

```
RRF(d) = Σ  w_i / (k + rank_i(d))     across rankings i, default k=60
```

Rank-only fusion, not score-summing: BM25 scores are unbounded and query-dependent while
cosine similarity is bounded (~0.3–0.7 in practice); summing would let BM25 dominate
regardless of relevance, and per-query min-max normalization is sensitive to a single
outlier. `k` softens the top (k=0 makes rank 1 worth twice rank 2; k=60 only 1.6% more).
`search.FuseRRF` / `FuseRRFWeighted` are pure functions tested against hand-worked numbers
and a property test (better ranks in every list always mean a higher score). `w_i` is an
optional per-list weight; plain RRF is all ones.

`internal/hybrid` fuses the BM25 ranking (`search.RankBM25`) and the dense ranking
(`dense.Searcher.Rank`), each to a depth of 1,000 documents. Three choices, each measured:

- **Bill identifiers are answered directly, before any fusion** (`search.IdentifierMatch`).
  Plain fusion demotes an exact match: with equal weights, identifier MRR falls from 1.000 to
  0.69 (doc level) or 0.61 (bill level), because dense's noise outvotes BM25's rank-1 hit.
  With the recommended weights it is far worse (recall 0.204), since any bill in dense's top 60
  then outscores BM25's first result. The shortcut is not an optimization; it is what makes a
  dense-weighted hybrid usable for identifiers at all.
- **Fusion granularity: documents or bills.** Bills have about 29 chunks, so BM25's best chunk
  and dense's best chunk of the same bill are usually different documents, and fusing chunks
  cannot see that both methods like the bill. Bill-level fusion collapses each ranking to bills
  first and returns each bill's best-fused passage. It edged out doc level (below).
- **A dense weight of 2**, chosen from a sweep rather than assumed (below).

### 4.8 Output contract

```json
{
  "query":   { "text": "...", "mode": "bm25", "rrf_k": null },
  "results": [{ "bill_id": "HB0002", "jurisdiction": "wy", "session": "2026",
                "title": "Fast Track Permits Act.", "section": "§16-13-102",
                "snippet": "...", "scores": { "bm25": 14.7, "dense": null, "rrf": null },
                "repository": "wy-legislation", "commit": "607c848", "path": "...",
                "kind": "passage" }],
  "truncation": { "returned": 10, "total_matching": 214, "limit": 10 },
  "caveats": [ "Amendments are excluded from the index..." ]
}
```

`mode` is `"identifier"`, `"bm25"`, or (Phase 6) `"hybrid"`; `dense`/`rrf` stay `null`
until Phases 5–6 fill them in, so the shape never changes under a caller once it exists.
`kind` (`"passage"` or `"identity"`, §4.6) is additive — introduced after this contract
was first written, without changing anything already in it.
Every result carries repository + commit + path — a citation without a commit is a
citation nobody can check, per PR #122's own stated rule. Line numbers were dropped from
an earlier draft of this contract: `Clean()` (§4.2) deliberately rejoins hard-wrapped
lines, so no exact correspondence to the original file's line numbers survives past it.
A citation is still fully checkable — open the file at that commit, search for the
snippet — just not by line span.

## 5. Phases

| Phase | What | Status |
|---|---|---|
| 0 | Environment: Go, duckdb, clone IL+USA (the PR's own verified jurisdictions) | Done |
| 1 | Walk + clean, no ML — `index --dry-run` | Done |
| 2 | Section-aware chunking — `--show-chunks` | Done |
| 3 | Hand-written BM25, end to end — `index --out`, `search` | Done |
| 4 | Eval harness — recall@k, MRR, nDCG against gold queries | Built; baseline committed; Gold B labeling pending |
| 5 | Dense retrieval — embeddings (Ollama) + exact cosine vector store | Built and measured |
| 6 | RRF fusion + tuning — three-way ablation (BM25/dense/hybrid) | Built and measured |
| 7 | Scale to all 56 jurisdictions | Designed |

**Phase 0–3, measured on the real full IL+USA+WY corpus**: 30,674 bills, 503,778
chunks, 339,070 distinct terms, 35s build time, 693MB index on disk. `search "rent"`
returns 20/20 genuine landlord/tenant/housing results — reproducing the PR's own
`"rent"`/`"Trenton"` false-positive as a passing regression test, since exact-term
tokenization can't produce that substring match by construction.

**Phase 3 amendment — bill identity searchable.** Added after the above was already
measured: an identity document per bill plus query-side identifier extraction (§4.6),
raising identifier recall@10 from 0.66 to 1.00 and title recall@10 from 0.89 to 0.99 on
300-query self-labeling gold sets (corrected numbers; see the corrections in §4.6), now committed at `eval/gold-identifier.jsonl` and
`eval/gold-title.jsonl`.

**Phase 4 — eval harness.** `internal/eval` (metrics, gold-set loader, runner, seeding and
candidate-pooling helpers) and the `eval`, `gold-seed`, `gold-subjects`, `gold-candidates`
and `gold-collect` subcommands are built and tested. Four gold sets, deliberately different:

- **Identifier and title (300 each, self-labeling).** The answer to "show me HB0002" is
  the bill(s) bearing that id, so no human labeling is needed; titles are used only if
  unique. A regression test for §4.6, not a measure of search quality.
- **Gold A — California subjects (39 queries, 429 relevant bills).** California's `subject`
  tags (94.4% of its bills carry one; IL and USA leave it empty, 0/3000 sampled each) decide
  which bills are correct answers; the query wording is human-written, because the tags are
  space-stripped (`Planningandzoninglaw`) and can't serve as query text. 24 topic and 15
  paraphrase queries; "paraphrase" is checked by script (no query word in more than 10% of
  the relevant bills' titles), because the first hand labels were wrong for 9 of 16. Each
  query is **scoped to California** (`eval.Query.Jurisdiction`): the answers are California
  bills, so other states' results are set aside before scoring. Without that, a
  meaning-based search is penalized for finding on-topic federal bills the labels don't
  list; see the results below.
- **Gold B — hand-written questions (50 drafted).** Pooled from BM25 plus alternative
  wordings, shuffled so ranking can't anchor the labeler. **Labeling is incomplete and not
  part of the baseline**: three questions have been labeled, unreviewed. See
  `eval/gold-handwritten-review.md`; `gold-collect --skip-unlabeled` collects what exists.

**BM25 baseline** (`__snapshots__/eval-bm25-*.json`, reproduced byte-for-byte by
`render-snapshots.sh`; il+usa+wy+ca = 35,739 bills, 1,001,123 chunks at 110 words / 22
overlap, 369,062 terms, `k=10`). The dense column is in Phase 5 below.

| set | queries | recall@10 | MRR | nDCG@10 |
|---|---|---|---|---|
| identifier | 300 | 1.0000 | 1.0000 | 1.0000 |
| title | 300 | 1.0000 | 0.985 | 0.988 |
| Gold A topic (scoped to CA) | 24 | 0.342 | 0.587 | 0.405 |
| Gold A paraphrase (scoped to CA) | 15 | **0.044** | 0.071 | 0.038 |

Paraphrase is the row Phase 5 exists to move: BM25 matches exact words, so "benefits for
former military service members" cannot find bills tagged `Veterans`. Read the Gold A rows
with two caveats. First, recall@10 cannot reach 1.0: some subjects have more than 10 bills,
and a perfect ranker scores 0.888. Second, the tag labels are incomplete: a relevant bill
without the tag counts as a miss, which lowers absolute numbers for every method alike.
With 15 and 24 queries, differences of a few hundredths are one or two hits, i.e. noise.
Use Gold A to compare methods on the same labels, not as an absolute quality score.

**Known weakness found while pooling candidates, not yet addressed:** BM25 here does no
stop-word removal, so "what happens if I get hurt at work" matches "Let's Get to Work Act".
To be measured with this harness, not guessed at.

**Phase 5 — dense retrieval.** Model: `all-MiniLM-L6-v2`-class (23M parameters, 384
dimensions, 256-token input limit), the same family govbot's Rust CLI uses. Two choices in the
first draft of this section were wrong and are corrected here, each after checking the
tools' own documentation and measuring:

- *Bleve is not an HNSW store.* Its vector search wraps FAISS (a C++ library that must be
  compiled separately, build tag `vectors`) and offers flat and IVF indexes. Dropped. The
  vector store is a hand-written exact cosine search over a flat float32 array: about
  1M x 384 x 4 bytes = 1.5 GB, roughly 400M multiply-adds per query spread across cores. Exact
  means no approximation error to confuse the eval. HNSW stays an option for Phase 7 scale.
- *hugot's pure-Go backend is not the first choice.* Its README calls that backend suited to
  "simpler workloads", recommends a C backend for speed, publishes no numbers, and says the
  library is "only built/tested on amd64-linux"; its fast ONNX backend on Apple Silicon
  needs a self-built Rust tokenizer library. The backend built first is **Ollama** over
  local HTTP (installed on the development machine, GPU-backed), behind an `Embedder`
  interface so hugot can be added as a second backend if it measures fast enough.

**Measured before writing any of it** (Apple M4 Max, 1,000 real chunks, `all-minilm`):
340 chunks/s at batch 64 (220 at batch 8), so embedding the full corpus takes on the order
of an hour, not the many hours a first estimate suggested; vectors come back already
L2-normalized; batch size does not change the vectors (minimum cosine 1.00000000 between
batch 8 and batch 64, and between repeat runs), so results are reproducible; "rent increase"
vs "landlord raises rent" scores 0.742 against 0.044 for "chocolate chip cookies". The
spike also exposed the token-limit problem described in §4.3. Expect dense-only to *lose*
to BM25 on identifier/proper-noun queries and *win* on paraphrase; confirming both is the
actual argument for hybrid, not an assumption to skip past.

**Phase 5 results.** The whole corpus is embedded: 1,036,862 documents (1,001,123 chunks
plus 35,739 identity documents), 1.60 GB of vectors, in 1 h 39 min at 174 documents/s. That
is slower than the spike's 340/s, which used chunks that never overflowed: overflow handling
(halving a refused batch around each overlong text) costs about 2.5x, and the run's first
hours were California's Budget Act appropriations, which overflow at 19% (dollar amounts,
dotted leaders, glued line numbers). Corpus-wide, 17,272 documents (1.67%) were cut to fit the
model's 256-token limit and are recorded by document number, so their vectors describe only the
start of their text. A search is 18 ms plus one query embedding. An exact local tokenizer,
which would route known-overlong texts around the slow path, would restore ~340/s; not built.

Dense against BM25 (`__snapshots__/eval-dense-*.json`, same corpus and gold sets, `k=10`):

| set | BM25 recall / MRR / nDCG | dense recall / MRR / nDCG | per-query (dense better / worse / tied) |
|---|---|---|---|
| identifier (300) | 1.000 / 1.000 / 1.000 | 0.094 / 0.050 / 0.056 | 0 / 295 / 5 |
| title (300) | 1.000 / 0.985 / 0.988 | 0.993 / 0.948 / 0.959 | 6 / 22 / 272 |
| Gold A topic, CA (24) | 0.342 / 0.587 / 0.405 | **0.447 / 0.722 / 0.529** | 16 / 6 / 2 |
| Gold A paraphrase, CA (15) | 0.044 / 0.071 / 0.038 | **0.146 / 0.235 / 0.134** | 10 / 2 / 3 |

Both predictions held. Dense **loses badly on identifiers** (a vector does not encode
`HB0002` as an exact string) and **wins on topic and paraphrase**, where the gap is
largest in relative terms: about 3.3x the recall on paraphrase. That contrast is the
argument for hybrid search. Even so, dense recall on paraphrase is only 0.146, and three of
fifteen paraphrase queries found nothing under either method. Ranking quality and
label completeness both limit that number, and the per-query counts (10 of 15 better)
say more than the averages at this sample size.

**The scope finding.** Unscoped, the paraphrase result looks far worse for dense: recall
0.025 (BM25 0.004), because dense returned federal bills for 79 of 150 results, e.g. nine
federal bills for "benefits for former military service members". Those bills are genuinely
about veterans' benefits; the labels just list California bills only. Scoping the query to
California moves dense from 0.025 to 0.146, versus BM25's 0.004 to 0.044. So a
meaning-based search is penalized more than BM25 by a label set that covers one state, and
the unscoped numbers (`eval-*-ca-subjects-unscoped.json`, from `eval --ignore-scope`)
understate it. A real user asking about their own state would want scoping too; there is no
`--jurisdiction` search filter yet.

**Phase 6 results.** Same corpus, gold sets and cutoff as before (`k=10`; Gold A scoped to
California); the hybrid column is the recommended configuration (`hybrid.Recommended()`: RRF
k=60, bill level, dense weight 2). recall / MRR / nDCG:

| set | BM25 | dense | hybrid |
|---|---|---|---|
| identifier (300) | 1.000 / 1.000 / 1.000 | 0.094 / 0.050 / 0.056 | 1.000 / 1.000 / 1.000 |
| title (300) | 1.000 / 0.985 / 0.988 | 0.993 / 0.948 / 0.959 | 1.000 / 0.972 / 0.979 |
| Gold A topic (24) | 0.342 / 0.587 / 0.405 | 0.447 / 0.722 / 0.529 | 0.454 / 0.725 / 0.536 |
| Gold A paraphrase (15) | 0.044 / 0.071 / 0.038 | 0.146 / 0.235 / 0.134 | 0.102 / 0.160 / 0.094 |

Per query, hybrid vs BM25 / vs dense (better / worse / tied): paraphrase 6/2/7 and 2/9/4;
topic 18/5/1 and 13/9/2; title 6/13/281 and 15/0/285.

**Hybrid is a compromise, not a winner.** It is never far from the best method on any kind
of question, and it is the only configuration that is good on all four; but it is not the
best on any except by a hair on topic, and on paraphrase it captures about 60% of dense's
nDCG gain over BM25 (0.094 against dense's 0.134) and loses to dense on 9 of 15 questions.
The acceptance rule (hybrid must score at least the *weaker* method on every set) held
everywhere, so there is no fusion bug; the shortfall against the stronger method is the
known limit of a static weight, which cannot know which method to trust for a given query.
A query-adaptive weight is the obvious next step and is not built.

**How the settings were chosen** (`__snapshots__/eval-hybrid-sweep-*.txt`, Gold A):
- *`k` barely matters.* Across k = 2 to 200, paraphrase nDCG stays in 0.05–0.075 at equal
  weights and topic in 0.48–0.53, within the noise of 39 queries. 60 was kept.
- *The weight is the real lever, and it is a tradeoff.* Bill-level nDCG at k=60:

  | dense weight | title | Gold A topic | Gold A paraphrase |
  |---|---|---|---|
  | 1 | **0.990** | 0.521 | 0.064 |
  | 2 | 0.979 | 0.536 | 0.094 |
  | 3 | 0.976 | **0.541** | 0.096 |
  | 10 | 0.969 | 0.522 | 0.112 |

  More dense weight helps paraphrase and topic and costs the exact-word title set; past about
  3 topic falls again. 2 gets most of the gain for a small cost.
- *Bill level beat doc level slightly* at the recommended weight (topic 0.536 vs 0.524,
  paraphrase 0.094 vs 0.090), and returns one passage per bill instead of repeating a bill.

**Caveats to keep in view.** The settings were chosen on the same queries they are reported
on, so the numbers are mildly optimistic; Gold B, unlabeled, is the intended hold-out. The
best weight depends on what people actually ask, which none of these sets measures. The
identifier shortcut catches bill ids, but a rare exact term that is not an id (a statute
number, an unusual proper noun) has no such protection and is exposed to dense's weight; the
gold sets barely test that, and the small title-set decline (MRR 0.985 to 0.972) is the only
signal. Hybrid needs Ollama for its dense half and fails loudly, rather than quietly falling
back to BM25, if it is down.

**Phase 7 — scale.** Full 56-jurisdiction clone (~23GB). Report measured bills/
versions/chunks — not the estimate from GitHub's truncated tree API used early in
planning, the real count from actually indexing it. Explicit edge-case jurisdictions:
Wyoming (corrupt vote rows, already handled upstream by PR #122), Massachusetts (11,287
bills, zero recorded roll-call votes), Alaska (vote totals with no individual member
rows) — chosen because they're exactly the cases where "no results" must not be
confused with "nothing happened."

## 6. Verification

Every number in this document is measured against the real corpus, not estimated —
`go test ./...` (46 tests as of Phase 3, built from real bill text and real bugs found,
not synthetic golden output) plus hand-run CLI verification:

```bash
govbot-rag index --govbot-dir ~/govbot_data --out ./index.gob
govbot-rag search --index ./index.gob "can my landlord raise my rent mid-lease"
govbot-rag search --index ./index.gob "rent"          # PR's own regression case
govbot-rag search --index ./index.gob "HB0002"        # identifier lookup
```

## 7. Open questions

- Issue #31 has a volunteer (`@frankies2727`, no PR since May) — worth a comment before
  proposing this upstream, to avoid duplicated work.
- #31 was filed before extraction landed in `actions/extract/`; confirm the remaining
  ask is the retrieval/projection half this builds, not extraction itself.
- Index artifacts are large and fully derived from source text — confirm they stay
  gitignored, never committed, in any eventual PR.
