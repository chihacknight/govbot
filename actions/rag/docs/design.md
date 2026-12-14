# govbot-rag: hybrid search over legislative text

Status (Dec 2026): Phases 0–6 built in Go and measured against the real corpus: BM25, an
eval harness, dense (meaning-based) search, and hybrid search fusing the two. One eval gold
set (Gold B) awaits label review. Phase 7, a Go MCP server over the same packages, was built
as a prototype and is superseded (§5). **Next: bring hybrid search to Govbot Desktop users by
porting it into the `govbot` CLI (Rust), where each user's computer indexes the states they
downloaded, and adding one tool to the `govbot-mcp` server** (§3.1, Phases 8–13). This document
describes the whole feature: what exists and what's next.

## 1. Problem

govbot turns legislative data into git repos anyone can clone, and PR #122 ("Govbot MCP
MVP") made that queryable from Claude Desktop — but only over metadata. Since then that
server (`actions/mcp`, TypeScript) has become what **Govbot Desktop** installs and connects to
Claude Code and Claude Desktop, alongside the `govbot` CLI it runs for every answer. Its
`query` tool still calls `govbot query bills --text`, so the gap below is still the gap
people hit: Claude works, but its answers about what bills *say* are not accurate. Verified in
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
PDFs for RAG"). The search reaches Claude through govbot's own MCP server, which runs
the `govbot` CLI, preserving PR #122's principle: the server owns no index and no data model,
so anything Claude says is reproducible from a terminal (§3.1).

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
- Not a second MCP server. The Go one (Phase 7) was a prototype; the product path is one
  new tool in the existing `govbot-mcp`, calling the `govbot` CLI (§3.1).
- Not a new runtime for users to install. Desktop users have no Ollama and no Go program,
  so the shipped version uses the embedding model `govbot` already runs for tagging.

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
cmd/govbot-rag/        CLI: index | embed | search | eval | gold-*
internal/corpus/       discover bills, resolve versions, clean text, resolve commits
internal/chunk/        section-aware windowing
internal/tokenize/     the one text→term boundary, shared by index and search
internal/index/        hand-written inverted index (BM25 half)
internal/vector/       exact vector store, a flat float32 file (Phase 5)
internal/embed/        embedding model interface; Ollama and fake backends (Phase 5)
internal/dense/        embed the corpus, rank by cosine (Phase 5)
internal/search/       BM25 scoring, identifier match, exact bill lookup, RRF, citations
internal/hybrid/       BM25 + dense fused by RRF (Phase 6)
internal/eval/         recall/MRR/nDCG harness and gold-set tooling (Phase 4)
```

### 3.1 Getting it to Desktop users: inside `govbot` (Phases 8–13)

The Go code proves the method, but no Desktop user can run it: its dense half needs Ollama,
and the app ships two programs, the Rust `govbot` CLI and the TypeScript `govbot-mcp` server
(built by `apps/desktop/scripts/build-sidecars.sh`), not a Go one. So the shipped version is
a port into `govbot`, and search stays **local**: each user's computer indexes only the
states they downloaded, with the embedding model `govbot` already runs for tagging
(all-MiniLM-L6-v2 through ONNX Runtime, the same model family as Phase 5; #345 already made it
batch, truncate at 256 tokens, mean-pool and L2-normalize, which is what search needs). The
only network use is the one-time model download `govbot tag` already does; no question or
bill text leaves the machine.

```
DOWNLOAD  (Desktop's Data tab, govbot clone)        unchanged; never indexes

INDEX JOB  govbot index bills                        a separate process, on the user's computer
  (Desktop starts it after a download; CLI users run it; stop and resume any time)
  for each repo whose bills changed:
     text → clean → chunks → BM25 postings     stage 1: minutes, search works at once
                           → vectors           stage 2: slow, resumable
  saved in <data folder>/index/<repo>/bills/          (never committed to git)
  govbot index status                                 per repo: BM25 ready, vectors n of total

QUESTION IN CLAUDE
  govbot-mcp tool search_bill_text
    → govbot query passages --text "..." [--jurisdiction il]
        bill-id shortcut → BM25 + dense → RRF → cited passages (JSON)
```

Why the CLI and not the Go program beside it: Go is not faster here (embedding speed is set by
the model runtime, load time by the file format, and BM25 is simple loops in either language);
running the model locally from Go means hugot, "only built/tested on amd64-linux" (§5,
Phase 5); one Rust program fits Desktop's release, Windows and version machinery as it stands;
the index storage (`govbot index`, #346, "the bill-vector/BM25 … indexes") is already in
the CLI; and every answer stays reproducible with a `govbot` command.

What moves where. The Go code stays as the reference implementation and the yardstick: the
Rust port must reproduce the cleaning goldens byte for byte and the eval numbers within noise.

| Go (`internal/`) | Rust (`actions/govbot/src/`) | Notes |
|---|---|---|
| `corpus/` (walk, classify, extracted text, metadata, git) | `index/bills/corpus.rs` | authoritative version, amendments out, commit per repo |
| `corpus/clean.go` | `index/bills/clean.rs` | equal to `testdata/*.golden.txt` |
| `chunk/` | `index/bills/chunk.rs` | 110 words, 22 overlap, section-aware, identity header |
| `tokenize/` | `index/bills/tokenize.rs` | shared by build and search |
| `index/` (gob) | `index/bills/bm25.rs` | a format that loads fast in a fresh process |
| `vector/`, `dense/build.go`, `embed/` | `index/bills/vectors.rs` | `embeddings::EmbeddingService::embed_batch` |
| `search/`, `hybrid/`, `dense/search.go` | `query/passages.rs` | identifier shortcut, RRF k=60, bill level, dense weight 2 |
| `eval/` and `eval/*.jsonl` | stays in Go | gains a searcher that runs `govbot query passages` |

**Indexing is its own job (decided with the lead, Dec 2026).** It runs as sources are
downloaded, not inside `clone`, and must work on anything from a Raspberry Pi to a
workstation, using what the machine has. It follows the shape of govbot's contribute daemon
(`actions/govbot/src/contribute_daemon.rs`):

- **Separate and incremental.** `govbot index bills` walks the repos whose #346 manifest says
  bills changed, so a new download is picked up the next time the job runs; `clone` stays fast.
- **Controllable.** One lock per data folder, so two jobs never race; stopping it at any point
  (SIGTERM, Desktop's Stop) is safe, because files are replaced whole and vectors are written in
  checkpointed blocks; the next run resumes. Progress goes to `<data folder>/index/events.jsonl`,
  which `govbot index status` reads.
- **Staged.** BM25 first, which takes minutes and makes search usable at once; vectors second.
  Search uses whatever is ready and says which in its caveats.
- **Sized to the machine.** Defaults come from the core count and free memory, so a Pi gets one
  or two threads and small embedding batches and a workstation uses its cores; `--jobs` (or
  govbot's existing `GOVBOT_JOBS`) and a low-priority switch for Desktop override them.
- **Bounded memory.** This is the binding constraint: the Go build of four states peaked at
  **8.6 GB** (Dec 2026, this corpus), more than a Pi has, because it holds the whole index in
  memory. The Rust build streams bills and writes postings in sorted segments merged on disk;
  search reads a term dictionary and only the postings for the query's terms, and scans
  vectors in blocks or memory-maps them. Target: one large state built and searched in about
  1 GB.

Three more things change in the port, on purpose:

- **Jurisdiction scope becomes exact.** Each repo has its own index, so `--jurisdiction il`
  loads only Illinois's. That removes the over-fetch approximation the Phase 7 prototype had to
  state as a caveat. Across several repos, BM25 uses combined statistics (sum `N` and each
  term's `df`, recompute the average length) so scores stay comparable; cosine already is.
- **Updates re-embed only what changed.** #346's manifest says which bills changed since the
  last build; each chunk's vector is kept by the sha256 of its text, so an update embeds only
  new text. BM25 postings are rebuilt whole (seconds).
- **No vectors means BM25 with a caveat, not an error.** Phase 6's hybrid fails loudly when
  Ollama is down, which is right for an experiment; a product must still answer, and say it
  answered by exact words only.

### 3.2 The bill text is moving: `substance.jsonl`

The corpus reads `files/*_extracted.txt` from each repo's main branch. Upstream is moving
to a **lean layout** (`actions/substance/lean.py`): originals and their `*_extracted.txt` move
to a `files` branch, and each bill gets a `substance.jsonl` (#480,
`schemas/govbot.substance.schema.json`) whose lines carry the bill's parts (full text,
summaries, statutes, fiscal notes) with a `text` field and where each came from. Not yet
applied to the data repos. The Rust reader therefore sits behind one `BillText` seam:
`*_extracted.txt` first, `substance.jsonl` added once repos convert (Phase 13). Its version
labels (`label`, `version`) replace the `Source: versions - <note>` header §4.1 reads today.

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

**Fixed (Dec 14, 2026): overlap could nearly double a window.** What it was:
`tailOverlap` always carries at least the last whole paragraph into the next window, however
long it is, and the next paragraph is then added on top. In Wyoming HB0002 a 108-word
paragraph carried over gives windows of 140 and 181 words against the 110 target. A window
that long can pass the model's 256-token limit, so its tail is missing from its vector; this
is likely part of the 1.62% cut at embedding. The Go test missed it because it checks sizes
with overlap off. The Rust port reproduces it on purpose so the parity eval (Phase 10)
compares like with like. The fix, after parity: carry a paragraph over only if it fits in
`OverlapWords` (or carry the last `OverlapWords` words), in Go and Rust together, then
re-embed and re-run the eval and keep it only if the numbers hold.
The fix, in Go and Rust together: carry the trailing whole paragraphs that fit in
`OverlapWords`, and when even the last one is longer, its last `OverlapWords` words; never more.
HB0002's longest window went from 181 words to 130. Rust's index key gained
`chunk::CHUNKER_VERSION` (2), recorded in meta.json, so older indexes show as outdated and
rebuild, keeping the vectors of unchanged passages. On the four-state folder: 1,069,627 passages
(was 1,071,625); Wyoming and Congress changed (1,145 and 11,577 passages re-embedded, 6 min in
all); Illinois and California not at all, their extracted text being short paragraphs. Passages
cut at 256 tokens: Wyoming 64 → 33, Congress 4,578 → 3,908, Illinois and California unchanged
(4,161 and 9,114: long single paragraphs, not overlap). The eval held: keyword-only scores equal
Go's as before (the same 3 tie orders differ); govbot hybrid California topics MRR 0.506 → 0.509,
recall 0.316 → 0.319; every other set unchanged. Go's own dense and hybrid snapshots
(`eval-dense-*`, `eval-hybrid-*`) were not re-run (they need Ollama), so they still describe the
old chunking.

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
(il+usa+wy+ca) fit comfortably in memory. Users of the shipped version index only the states
they download, which is smaller still (§3.1).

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

`mode` is `"identifier"`, `"bm25"`, `"dense"`, `"hybrid"`, or `"lookup"` (an exact bill
fetched by jurisdiction + session + id, by the Phase 7 prototype, now deleted); `dense`/`rrf` stay
`null` when a method didn't run, so the shape never changes under a caller once it exists.
The shipped version (Phase 10b) keeps its substance in `schemas/govbot.query.passages.schema.json`
but speaks govbot's own vocabulary: each result is `state, session, id, bill` (the bill folder,
which with state and session is `govbot query bill`'s key, as in `query catalog`), `title, kind,
section`, the whole passage as `text` (about 110 words; Go cut a 240-character snippet), `scores`
and a `citation {repo, commit, path}` like every other `govbot query` row. A `coverage` list names
each repo asked for and its index: ready, outdated (older than the repo's commit, still searched),
missing or unreadable (not searched, with a caveat).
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
| 7 | Go MCP server over the same packages (`cmd/govbot-rag-mcp`) | Prototype; superseded by 8–12, deleted |
| 8 | Measure for the port: CPU embedding speed, Ollama vs ONNX vectors, index load time | Done |
| 9 | Rust: read, clean, chunk (`govbot`), goldens equal to Go's | Done |
| 10 | Rust: `govbot index bills` (BM25, then vectors) and `govbot query passages`; eval parity with Phase 6 | 10a–10c (BM25 build, search, parity, job controls) done; 10d (vectors, hybrid) done |
| 11 | MCP: `search_bill_text` tool in `govbot-mcp`, server instructions, a scenario | Built; run in Claude Desktop on a Mac (Dec 14) |
| 12 | Desktop: build the index after each download | Built; run on a Mac (Dec 14) |
| 13 | Read `substance.jsonl` once the data repos use the lean layout (§3.2) | Planned |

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
  means no approximation error to confuse the eval. HNSW stays an option if Phase 8's load-time
measurements call for it.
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
understate it. A real user asking about their own state would want scoping too. The Go CLI
has no `--jurisdiction` search filter; the Phase 7 prototype filters after ranking, and the
port makes it exact with one index per repo (§3.1).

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

**Phase 7 — Go MCP prototype (superseded, deleted Dec 2026; it is in git history before
that).** `cmd/govbot-rag-mcp` served the Go packages over MCP (stdio, the official Go SDK)
with two tools; `__snapshots__/mcp-surface.json` was its tool surface:

- `search_legislation(query, jurisdiction?, limit?)`: hybrid when started with `--vectors`
  (Ollama needed), else BM25. Limit 10 by default, 50 at most. A jurisdiction is filtered
  *after* ranking: it asks for 5x the limit (at most 500) and says in its caveats that a
  relevant result below that depth would be missed.
- `get_bill(jurisdiction, session, bill_id)`: every chunk of one bill in document order, by
  `search.LookupBill`. All three keys, because ids are not unique (1,447 shared; California's
  and Illinois's `SB105` are different bills); the bill's identity document is left out.

It loads the index and vectors once at startup (~2.9 GB; reloading per call was the reason not
to shell out to `govbot-rag`), and guards stdout, since one stray print breaks the MCP
transport with no error shown. Its tests cover the limit rules, the over-fetch, a dead
embedder becoming a visible tool error, and `get_bill` disambiguation.

Why it is not the product: Desktop users have no Ollama and no Go program; it would be a
second server beside `govbot`; and it answers from its own index rather than through the
`govbot` CLI. What carries over to Phase 11: the two-question split (find by topic versus
fetch one known bill; `govbot query bill` already does the second), the limit rules,
stating any approximation in caveats, and turning failures into tool errors.

**Phases 8–13 — the port into `govbot`.** The design is in §3.1. The work, in order, each
step one PR that also updates this document:

- **Phase 8, measure first.** Three numbers decide the design, so they are measured before
  any product code: (1) `EmbeddingService::embed_batch` speed on CPU over 1,000 real chunks,
  which gives first-index time per state (Illinois is about 370k chunks); (2) cosine between
  Ollama's and ONNX's vectors for the same chunks, which says whether Phase 5's dense numbers
  are a fair target; (3) the time to load one state's postings and vectors in a fresh
  process, cold and warm, which decides between plain reads and memory-mapping, since every
  `govbot` call starts fresh; (4) the same with one thread and peak memory recorded, for
  Pi-class machines (on a real Pi if one is available). Before this, the Go baseline is rebuilt on the current data and
  `render-snapshots.sh` re-run, so the targets are current.

  *Baseline rebuilt (Dec 11, 2026).* On the il/usa/wy/ca-legislation repos (37,851 bills,
  1,109,476 documents including identity docs; commits in `eval-bm25-corpus.txt`), the
  committed snapshots are the Rust port's targets. Embedding with Ollama on an RTX 3080 Ti took
  1 h 39 min (187 docs/s); 1.62% of documents were cut at 256 tokens. The full
  `render-snapshots.sh` with vectors took 11 min and peaked at **12.4 GB** (one eval holds the
  index and all vectors), which is why the first attempt was killed on a 15 GB machine. Against
  the Phase 5/6 numbers: identifier hybrid MRR 1.000 (unchanged); title hybrid MRR
  0.972 → 0.968 and dense 0.948 → 0.939, because a few titles now have a second same-titled
  bill, so the expected one sometimes ranks 2nd; Gold A hybrid topic MRR 0.725 (unchanged),
  paraphrase 0.160 → 0.148 (15 queries, one bill moving a place); dense Gold A 0.534 → 0.533.
  The weight sweep still supports dense weight 2; no recommendation changes.

  *Measured (Dec 11, 2026; WSL2, 20 cores, 15 GB, no GPU used).* Run with
  `actions/govbot/tests/phase8_measure.rs` (ignored by `cargo test`; its header gives the
  commands), on the il/usa/wy/ca-legislation repos.

  | What | Result |
  |---|---|
  | Text stage (read, clean, chunk; one thread) | 1,071,625 passages, exactly Go's count; ca 17 s, il 40 s, usa 75 s, wy 2 s; peak **49 MB** |
  | ONNX embedding, all cores | 75.8 passages/s, peak 621 MB |
  | ONNX embedding, 4 / 2 / 1 threads | 57.6 / 36.6 / **20.4** passages/s, peak ~590 MB each |
  | Passages over 256 tokens | 13 of 1,000 (1.3%; Go measured 1.62% over everything) |
  | ONNX vs Ollama, same 1,000 passages | cosine ≥ **0.99999** on every one, truncated ones included |
  | 500,000 vectors (768 MB, about Congress's size) | read whole 0.37 s + scan 0.08 s, peak 770 MB; read and scan in 16 MB blocks 0.17 s |

  What follows from them:
  - **Phase 5/6's dense and hybrid numbers are a fair target**: govbot's ONNX model gives
    Ollama's vectors, so Phase 10's parity check needs no allowance for the model.
  - **Embedding is the slow part, and it is CPU-bound.** At all cores this machine would take
    about 4 h for the four states (1.1M documents; Ollama on the GPU took 1 h 39 min) and about
    70 min for Illinois alone. One thread is 20 passages/s here; a Raspberry Pi core is several
    times slower, so a large state there is a job of many hours to a day (an estimate: no Pi was
    measured). That confirms BM25 first, vectors in the background, resumable, and re-embedding
    only changed passages.
  - **The text stage and BM25's inputs fit a Pi easily** (49 MB), so search can be offered
    soon after a download on any machine.
  - **The model costs about 600 MB of RAM** whatever the thread count, so on a 1 to 2 GB Pi the
    index job should run the model in one process and keep everything else streamed.
  - **Search can scan vectors in blocks**: 16 MB at a time was as fast as holding the file, with
    no 770 MB peak, so memory-mapping (a new dependency) isn't needed for speed. These are
    warm-cache reads (the cache can't be dropped without root here). From a cold disk the
    768 MB file costs what the disk allows: well under a second on an SSD, but roughly 10 to
    20 s on a Pi's SD card. So vectors should be stored smaller for small machines (float16
    halves them, int8 quarters them), measured in Phase 10 for any loss in accuracy.
  - Not measured yet: postings load time, since the Rust postings format doesn't exist; Phase
    10 measures it with the format (term dictionary, then only the query's postings).
- **Phase 9, text.** `index/bills/{corpus,clean,chunk,tokenize}.rs`, ported function by
  function behind the `BillText` seam (§3.2). The Go goldens (`testdata/wy_hb0002*`) are
  copied to `actions/govbot/tests/fixtures/bill_text/` and must match exactly; the Go chunking
  tests are ported (overlap, section boundaries, mid-paragraph headings, Congress `SEC.`). A
  small extracted text is added to `actions/govbot/mocks` so the snapshot tests can index
  something. *Done so far:* `clean.rs` and the extracted-text header reader
  (`extracted_text.rs`); both Wyoming goldens match the Go output byte for byte
  (`tests/bill_text_clean.rs`). Go's `\d` and `\s` are ASCII only, so the Rust version matches
  them by hand rather than with Unicode-aware regex classes. `chunk.rs` too: every passage
  Go makes for both Wyoming versions (text, section, word count) is checked exactly against
  goldens Go wrote (`tests/bill_text_chunk.rs`); `Options::default()` is the documented
  110/22, unlike Go's zero value. It keeps Go's overlap problem (§4.3) until both are fixed.
  `tokenize.rs` too (ASCII letters and digits, lowercased, as in Go; Go's tests ported).
  `corpus.rs` too: it finds bills with govbot's own scanner (`scan::for_each_bill_in`), so a
  session held by both `<state>-legislation` and a session pair (`il-104th`, `ca-20252026`) is
  read once, from the pair, which the Go walker didn't do; then classifies each
  `*_extracted.txt` by its header note and picks the version as Go does. Checked on the real
  il/usa/wy/ca-legislation repos (Dec 11, 2026): the same 38,580 bills, the same 729 without
  text, and the same version picked for every bill (`tests/bill_text_corpus.rs` covers the
  rules and the two-repo case on a small fixture). Phase 9 is complete apart from the mock
  data for Phase 10's snapshot tests.
- *Phase 10a done (Dec 12, 2026): the keyword index and `govbot index bills`.* `bm25.rs`
  writes and reads one repo's index folder (meta.json; bills.bin; docs.bin + docs.off;
  doclen.bin; terms.bin, a sorted dictionary; postings.bin, document gaps and frequencies as
  varints). Postings collect in memory up to 32 MB, spill to sorted segment files and are merged
  at the end (a test checks a one-document-per-segment build is byte-identical to a one-segment
  build). `build.rs` builds a repo from the Phase 9 pieces: one identity document per bill
  (`Identity::header("")`) plus its passages, BM25 lengths in words as before. A key (format,
  chunk settings, HEAD commit, sessions read) decides whether a repo is current; each build goes
  to `bm25-<key>/` and `bm25.current` switches to it in one rename, so a search never sees a
  half-built index. `govbot index bills` now builds (`--dry-run` is the old report,
  `--commit-manifest` keeps its meaning) and records #346's manifest after a successful build.
  The manifest hashes metadata and votes but not bill text, so the commit, not the manifest,
  decides a rebuild. Measured on the full data folder (11 repos): **3 min 46 s, peak 104 MB**
  (the Go build peaked at 8.6 GB); old `<state>-legislation` copies of sessions now held by a
  session pair are skipped (`no_bills`); `wy-2025` and `ca-20272028` have no bill text in their
  repos at all. About 700 MB on disk, mostly passage text kept for snippets. Opening an index
  takes 7 to 16 ms and a term's postings under 1 ms even for "the" (431,000 Congress passages);
  peak 51 MB with every index open (warm cache; PHASE8=load in `tests/phase8_measure.rs`).
  Building is one repo after another on one thread; parallel repos, the lock, status and
  stop/resume are 10c.
- *Phase 10b done (Dec 12, 2026): `govbot query passages` and BM25 parity.* `query/passages.rs`
  opens the indexes of the asked-for jurisdictions' repos and answers a bill number (the whole
  question, else the first bill-shaped word some indexed bill has; case and spaces ignored,
  zeros not) with that bill's passages, several same-numbered bills taking turns; anything else
  with BM25. Several repos are scored as one corpus: N, df and the average length are summed
  first (a unit test checks that splitting documents across repos changes no score). The index
  format went to 2: each bill records its first document, so a bill's passages are a range. One
  question costs about 0.07 s and 95 MB on the four-state corpus. **Parity:** the eval gained
  `--mode govbot`, which runs `govbot query passages` per gold query
  (`__snapshots__/eval-govbot-bm25-*.json`, named `eval-govbot-*.json` until 10d; `render-snapshots.sh` runs it when `GOVBOT` and
  `GOVBOT_PARITY_DIR` are set). Over the same four `*-legislation` repos (built by govbot: the
  same 37,851 bills, 729 without text and 1,071,625 passages as the Go index) the identifier,
  title, Gold A and unscoped Gold A reports equal the Go BM25 ones in every overall and per-category
  number and in every query's top score. Of 678 query runs, three rank lists differ, from two
  queries, all by the order of tied results: Go's index holds California's special session before its regular one, govbot's
  after ("show me AB1"; "personal income tax credits", where a run of passages share one score,
  24.997687). A whole data folder can't be used for this check: govbot reads a session from its
  newer session repo, the Go index read the old one.
- *Phase 10c done (Dec 12, 2026): the job controls.* `index/job.rs`, after
  `contribute_daemon.rs`: a lock per data folder (`index/index.lock`), an event log
  (`index/events.jsonl`), `govbot index status` (each repo's index state, shared with `query
  passages`' coverage, and the last build read back from the log: running, finished, or stopped
  with the repos it was in the middle of), and `--jobs N` / `GOVBOT_JOBS`. A failed repo no longer
  ends the run: it is reported, left unrecorded, and the command exits non-zero. Stop is "kill the
  process", already safe; resume is "run it again". Measured on the four `*-legislation` repos,
  with the bill files in the disk cache: 1 job 22 s / 104 MB, 2 jobs 15 s / 154 MB, 4 jobs 10 s /
  221 MB (as long as the biggest repo, Congress); about 55 MB per extra job, so the default
  assumes 128 MB a job, uses at most half of Linux's `MemAvailable`, one job per core, at most 4.
  **Cold, the build is bound by the disk**: the same one-job build took 260 s the first time
  (reading a million small files), and the full data folder's 3 min 46 s in 10a was mostly that.
  Not measured yet: whether more jobs help a cold build (on an SSD probably, on an SD card
  probably not), which needs a way to empty the disk cache. A real kill during a two-job build
  left `status` at `stopped` with the two repos in progress named; the next run skipped the
  finished repo and built the other three in 10 s. Low priority is left to whoever starts the
  process (`nice`; Desktop in Phase 12 through its spawn flags), so govbot needs no
  platform-specific code for it.
- *Phase 10d done (Dec 13, 2026): vectors and hybrid search.* `index/bills/vectors.rs`: stage 2 of
  `govbot index bills` (`--stage bm25` stops after stage 1) gives every document the
  all-MiniLM-L6-v2 vector (ONNX, 384 numbers, L2-normalised; the model `govbot tag` already
  downloads) of Go's `Doc.EmbedText` (identity line with section, a blank line, the passage; an
  identity document alone). Three files beside the keyword files: `vectors.bin` (f32 rows, made
  full size at the start), `vectors.done` (a byte per document: 0 not yet, 1 done, 2 done but cut
  at 256 tokens) and `vectors.json` (model, dims, docs, done, truncated). Blocks of 512 are
  written and synced before they are marked done, so a kill loses at most one block and the next
  run resumes. A rebuilt index first copies the vectors of documents whose text is unchanged
  (`carry_over`, by sha256), so a nightly update embeds only what changed. One repo at a time,
  the model on every core unless `--jobs` / `GOVBOT_JOBS` is given. **Search**: `query passages`
  ranks the top 1000 by BM25 and by cosine (scanned in blocks of 4,096 rows, about 6 MB), fuses
  them by RRF per document, keeps each bill's best passage, and orders bills by a second RRF
  (k 60, meaning weight 2: Go's `hybrid.Recommended`); `mode: hybrid`, scores `{bm25, dense,
  rrf}`. No vectors anywhere, or no model, gives `mode: bm25` with a caveat; partial vectors and
  cut passages get caveats too; coverage gives each repo's `vectors` (done of docs).
  `GOVBOT_EMBEDDER=none` turns meaning off (for the keyword parity), `fake` is a word-hash
  vector for tests. **Measured** (20 cores, nice 19): Wyoming 7,559 documents in 96 s, peak
  640 MB (89 s inside the full run); California 286,102 in 55 min, Illinois 314,275 in 64 min,
  Congress 501,540 in 101 min: 1,109,476 documents in 3 h 40 min, 80 to 83 a second throughout,
  under 700 MB. Cut at 256 tokens: California 3.2%, Illinois 1.3%, Congress 0.9%, Wyoming
  0.85%. Disk: 1.5 KB a document (420 MB California, 461 MB Illinois, 735 MB Congress), about as
  much again as the keyword files; f16 or int8 rows would halve or quarter it, left for later.
  A hybrid question over the four states costs about 0.8 s and 310 MB (warm disk cache; the
  scan reads every row, 1.6 GB), over Wyoming alone 0.15 s and 200 MB; a bill number still
  0.06 s. **Keyword parity holds**: with `GOVBOT_EMBEDDER=none` the four keyword reports are
  byte for byte the 10b ones. **Hybrid parity** (`eval-govbot-hybrid-*.json` against Go's
  `eval-hybrid-*.json`, whose vectors came from Ollama): identifier 1.000 and title MRR 0.968,
  the same as Go in every overall number and every query's reciprocal rank; Gold A MRR 0.506
  (Go 0.503), topic 0.728 (0.725), paraphrase 0.151 (0.148), recall and nDCG equal or a hair
  higher: two queries ("California State University policies", "county jails and detention")
  find their first right bill one place higher, none lower. Of 639 result lists 590 are
  identical and the rest share 99.6% of their bills, the differences being ties and the last
  decimals of ONNX versus Ollama vectors. Unscoped Gold A, which Go never ran with hybrid: MRR
  0.450 (BM25 0.325).
- **Phase 10, index and search.** The index job above: `govbot index bills` writes BM25,
  then vectors, under `<data folder>/index/<repo>/bills/`, atomically, and commits #346's
  manifest only on success (#346's diff report stays available as a dry run); `govbot index
  status` reports progress. `govbot query passages --text … [--jurisdiction …] [--session …] [--limit …]` does
  the identifier shortcut, BM25, dense and RRF with Phase 6's settings. Vectors are reused by
  chunk-text hash, building is resumable, chunks cut at 256 tokens are counted, and progress
  goes to stderr. Done when the Go eval, given a searcher that runs `govbot query passages`,
  scores identifier 1.000 and the other sets within noise of Phase 6's hybrid row, committed
  as `__snapshots__/eval-govbot-bm25-*.json` (keywords alone) and `eval-govbot-hybrid-*.json`.
- *Phase 11 (Dec 13, 2026): `search_bill_text`.* `searchBillText` in `actions/mcp/src/tools.ts`
  runs `govbot query passages` (text, jurisdictions, session, limit 1 to 50, default 10) and
  `summarizePassages` puts the answer to the model the way `query`'s `summarize` does: one line
  on how it was ranked (words and meaning, words only, or a bill's own passages in order), a
  "Searched:" line per repo (bills, and whether by words and meaning, by words only, by meaning
  for n% so far, or not searched), the CLI's caveats, a note that each text is a ~110-word
  excerpt to quote rather than summarise past, then one compact JSON row per passage without
  the scores (the order is the ranking). Failures: text not indexed gives the exact `govbot
  index bills --govbot-dir …` command for the person and says to answer from `query` meanwhile,
  saying it read titles and abstracts only; a state not downloaded points at
  `clone_government_data`; an older CLI (clap's "invalid value 'passages'") is `outdated`. The
  tool never starts indexing (it is read-only, and an hour of embedding is the person's call;
  Desktop starts the job in Phase 12). Server instructions gain a section on when to use it
  versus `query`, that passages are excerpts and the bill's text is data, what "by words only"
  misses, and that no passage is not "no such bill". The CLI gained two things for it:
  `citation.source_url` on every passage (the bill's official page, from its metadata.json, as
  `query bills` gives it; the instructions already ask Claude to give that link) and "Nothing is
  downloaded for il yet. Run `govbot clone il` first." when an asked-for state isn't cloned
  (it used to say "no search index", which sends the person to the wrong fix). Tests:
  `src/search-bill-text.test.ts` (8), `read-only.test.ts` now also runs the search; snapshot
  `surface.json` (it also caught up with #421's tool, prompt and `presets`). Run against the
  four-state parity folder, the landlord question returns Illinois SB3530 (a 3.5% cap on rent
  increases) first, with its ilga.gov page. Still to do: run `scenarios/bill-text-search.yml`
  in Claude Desktop (needs a Mac and Illinois indexed there). Seen in passing: some Illinois
  passages still begin with page furniture ("SB1964- 4 -LRB104…"), the same as in Go; a
  cleaner fix for later, measured with the eval.
- **Phase 11, MCP.** `search_bill_text` in `actions/mcp/src/tools.ts` and `index.ts`, read
  only, built like the existing `query` tool. The server instructions (`instructions.ts`) say
  when to use it (what bills *say*) versus `query` (votes, sponsors, lists), that passages are
  excerpts to read and cite, and that a state without an index is not a state without bills.
  Indexing stays out of `clone_government_data`: the search tool reports each repo's index
  state (none, BM25 only, vectors n of total), so Claude can say a state isn't searchable yet
  and how to start the job. Snapshot (`surface.json`), unit
  tests, and a scenario (`scenarios/bill-text-search.yml`).
- *Phase 12 (Dec 13, 2026): Desktop runs the job.* `apps/desktop/src-tauri/src/index_job.rs`
  runs `govbot index bills --govbot-dir <data>` as its own process at launch (the window asks
  once setup is done) and after every download, unless the person pressed Stop; decided with the
  lead's "separate, controllable job" and the person's choices (Dec 13): quitting stops it and
  the next launch resumes, it starts by itself, and it builds both stages. Low priority: `renice
  -n 10` right after the spawn on Mac and Linux, before the CLI loads the model or starts workers
  (their threads inherit it); `BELOW_NORMAL_PRIORITY_CLASS` on Windows. One job at a time is the
  CLI's lock; the app adds "run once more" when a download lands during a build (the build lists
  repos when it starts). Stop kills the process (safe) and sets `index_paused` in
  desktop-settings.json until Resume; quitting (`RunEvent::Exit`) and a folder change kill it
  without pausing. The window (`src/searchIndex.ts`, 8 tests) shows one line under the Data
  heading (making searchable: "Illinois: understanding meaning, 40% (about 35 min left)" with
  Stop; paused with Resume; failed with its last line; all searchable; or "Not searchable yet:
  …" with "Make searchable") and, on each downloaded tile, "Searchable by Claude", "Searchable
  by words, by meaning 8%" or "Not searchable yet", grouped by a new `jurisdiction` field in
  `govbot index status`'s repo rows (folder names like `il-104th` don't match the catalog's).
  `cli_contract.rs` lists `index bills` and `index status`. Deleting a state used to leave its
  `index/<repo>` folder (searched no more, since search reads only cloned repos). Since Dec 14,
  `govbot delete` removes `index/<folder>` with each clone folder (`git::delete_index_of`,
  also one left by an older govbot), and Desktop stops the index job for the delete and starts
  it again after.
- *First run on a Mac (Dec 14, 2026), Apple Silicon, macOS 15.6.1, `npm run tauri dev`.*
  Downloading Wyoming started the job by itself; Stop, Resume and quitting mid-build behaved as
  above. Claude Desktop, asked "Use govbot: what have Wyoming bills said about property tax
  relief for seniors? Quote the bill text.", called `search_bill_text` (wy-2026 by words and
  meaning) and ranked HB0045, the long-term homeowner exemption that became law, first. What it
  showed, and what was changed for it:
  - *Half the results were identity lines* (5 of 10), which hold no text. The fusion now shows
    each bill as its best-fused passage, or, for a bill that ranked only by its identity line,
    its best BM25 passage from below the depth; the identity line only when no passage of it
    ranked. The bills and their order are RRF's as before, so the eval can't move; on the same
    question all 10 rows are passages.
  - *Struck-out words ran together* ("fourth Monday in May March 1"). Each row now carries
    `redline`, read from its text file's `Visual Markup Detected` header, with a caveat and a
    line in the server instructions (9 of the 10 Wyoming rows: its bills amend statutes in
    redline).
  - *Claude read whole bills with its own grep and sed.* The instructions and the summary now
    say that a bill number (with jurisdiction and session) returns that bill's passages in
    order, and the summary says how many it has when they don't all fit.
  - *Newer repos have no text* (wy-2025, wy-2027: no `*_extracted.txt`): Phase 13.
- **Phase 12, Desktop.** After each download the app starts the index job as its own
  low-priority process (never inside the download, and a failure never fails it), and the Data
  section shows its status with Stop and Resume. `cli_contract.rs` lists `index bills` and
  `index status`.
- **Phase 13, `substance.jsonl`.** The second `BillText` reader, then the Phase 10 eval again.

Scale changes meaning here. The old Phase 7 plan was to index all 56 jurisdictions (~23 GB) on
one machine. Each user now indexes only what they downloaded, so the numbers that matter are
per state: first-index time, disk size, and load time (Phase 8). The edge-case jurisdictions
named for that plan still matter for answers: Massachusetts (11,287 bills, no recorded
roll-call votes) and Alaska (vote totals without member rows), where "no results" must not be
confused with "nothing happened".

**Risks.** CPU embedding may make a large state's first index slow, on a Pi very slow; BM25
is built first, so search works at once, and vectors follow in the background. Per-call load time may need
memory-mapping, a new dependency. The port may drift from Go; the goldens and the eval
catch it.

## 6. Verification

Every number in this document is measured against the real corpus, not estimated —
`go test ./...` (46 tests as of Phase 3, built from real bill text and real bugs found,
not synthetic golden output) plus hand-run CLI verification:

```bash
govbot-rag index --govbot-dir ~/govbot_data --out ./index.gob
govbot-rag embed --index ./index.gob --out ./vectors.bin          # needs Ollama + all-minilm
govbot-rag search --index ./index.gob "can my landlord raise my rent mid-lease"
govbot-rag search --index ./index.gob --mode hybrid --vectors ./vectors.bin "can my landlord raise my rent mid-lease"
govbot-rag search --index ./index.gob "rent"          # PR's own regression case
govbot-rag search --index ./index.gob "HB0002"        # identifier lookup
./render-snapshots.sh                                 # re-derive every committed eval number
```

Once the port lands (Phases 9–12), the same checks through `govbot`, plus the tests of each
piece it touches:

```bash
govbot clone il
govbot index bills
govbot index status
govbot query passages --text "can my landlord raise my rent mid-lease" --jurisdiction il
govbot query passages --text "HB 304" --jurisdiction il      # that bill first
cd actions/govbot && cargo test                              # goldens, chunking, BM25, snapshots
cd actions/mcp && npm run build && npm test && ./render-snapshots.sh
```

and the new scenario run in Claude Desktop, whose trace must show `search_bill_text`
returning cited passages.

## 7. Open questions

- *Resolved with the lead (Dec 2026):* go ahead, following recent PRs' conventions (PRs
  auto-deploy and review bots read the context); indexing is a separate, controllable job,
  graceful from a Raspberry Pi to a large machine (§3.1).
- Whether a Raspberry Pi is available to measure on, or Phase 8's one-thread numbers stand in.
- Issue #31 has a volunteer (`@frankies2727`, no PR since May) — worth a comment before
  proposing this upstream, to avoid duplicated work.
- #31 was filed before extraction landed in `actions/extract/`; confirm the remaining
  ask is the retrieval/projection half this builds, not extraction itself.
- Index artifacts are large and fully derived from source text. The Go ones stay out of git;
  the shipped ones live in each user's data folder (`<data folder>/index/`), never in a repo.
