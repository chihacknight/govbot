// Command govbot-rag indexes bill text cloned by `govbot clone` and serves
// ranked, cited passages over it via hybrid retrieval.
//
// This is Phase 1 of the build: `index --dry-run` walks the corpus and
// resolves every bill's authoritative version, without touching an
// embedding model or writing an index. It exists so that the discovery
// and cleaning logic can be verified against the real, messy corpus before
// anything ML-shaped is layered on top.
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"os/signal"
	"sort"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
	"github.com/chihacknight/govbot/actions/rag/internal/dense"
	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/eval"
	"github.com/chihacknight/govbot/actions/rag/internal/hybrid"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}

	switch os.Args[1] {
	case "index":
		runIndex(os.Args[2:])
	case "search":
		runSearch(os.Args[2:])
	case "eval":
		runEval(os.Args[2:])
	case "gold-seed":
		runGoldSeed(os.Args[2:])
	case "embed":
		runEmbed(os.Args[2:])
	case "gold-subjects":
		runGoldSubjects(os.Args[2:])
	case "gold-candidates":
		runGoldCandidates(os.Args[2:])
	case "gold-collect":
		runGoldCollect(os.Args[2:])
	case "help", "-h", "--help":
		usage()
	default:
		fmt.Fprintf(os.Stderr, "unknown command %q\n\n", os.Args[1])
		usage()
		os.Exit(2)
	}
}

func usage() {
	fmt.Fprintln(os.Stderr, `govbot-rag - hybrid search over cloned legislative text

Usage:
  govbot-rag index --govbot-dir <dir> --out <path> [--jurisdiction <locale>]...
  govbot-rag index --govbot-dir <dir> --dry-run [--show-versions] [--show-chunks]
  govbot-rag embed --index <path> --out <vectors> [--resume] [--limit N]
  govbot-rag search --index <path> "<query>" [--limit N] [--mode bm25|dense|hybrid --vectors <file>]
  govbot-rag eval --index <path> --gold <file.jsonl>... [--k N] [--json] [--mode bm25|dense|hybrid --vectors <file>]
  govbot-rag eval --mode govbot --govbot-dir <dir> --gold <file.jsonl>... [--govbot <bin>] [--jurisdictions ca,il,usa,wy]
  govbot-rag gold-seed --govbot-dir <dir> [--jurisdiction <locale>]... \
                        --out-identifier <file.jsonl> --out-title <file.jsonl> [--max N]
  govbot-rag gold-subjects --govbot-dir <dir> --jurisdiction <locale> [--min N] [--max N] [--samples N]
  govbot-rag gold-subjects --govbot-dir <dir> --jurisdiction <locale> --queries <file.tsv> --out <file.jsonl>
  govbot-rag gold-candidates --index <path> --questions <file.tsv> --out <review.md>
  govbot-rag gold-collect --index <path> --review <review.md> --out <file.jsonl>

  index:
    --govbot-dir      directory passed to 'govbot clone --govbot-dir' (contains repos/)
    --jurisdiction    restrict to these locale codes, e.g. --jurisdiction il --jurisdiction usa
                      (repeatable; default: every cloned repo)
    --out             build a real, searchable index and write it here
    --dry-run         discover and classify bills; print stats; write nothing (mutually
                      exclusive with --out)
    --show-versions   with --dry-run, also list every bill's versions and which was chosen
    --show-chunks     with --dry-run, also clean + chunk every bill and print chunk stats
    --target-words    chunk size in words (default 110); overlap scales with it unless
    --overlap-words   is given. Smaller chunks fit an embedding model's token limit.

  embed:
    computes a vector for every document in an index, using a model served by a local
    Ollama (run 'ollama pull all-minilm' once). It takes about an hour for the whole
    corpus, saves as it goes, and can be stopped with Ctrl-C and continued with --resume.
    --index           the index built with 'index --out' (required)
    --out             the vector file to write (required); refuses to overwrite one
    --resume          continue an existing --out; it must come from the same index and model
    --limit           stop after N new documents (for a trial run; the result is incomplete)
    --model           Ollama model (default all-minilm)
    --ollama-url      Ollama address (default http://localhost:11434)
    --batch           texts per request (default 64)

  search:
    --index           path to an index built with 'govbot-rag index --out'
    --limit           rows to return (default 20)
    --mode            bm25 (default) matches exact words; dense matches meaning; hybrid fuses
                      both by Reciprocal Rank Fusion (bill identifiers are still answered directly)
    --vectors         with dense or hybrid: the file made by 'embed' for this same index
    --ollama-url      with dense or hybrid: Ollama address (default http://localhost:11434)
    --rrf-k           hybrid: the fusion smoothing constant (default 60)
    --fuse            hybrid: bill (default: fuse bills, one passage each) or doc (fuse chunks)
    --dense-weight    hybrid: how much dense's vote counts against BM25's (default 2; 1 = equal)
    --no-identifier-shortcut   hybrid: send bill identifiers through the fusion like any query

  eval:
    --index           path to an index built with 'govbot-rag index --out'
    --gold            gold-set JSONL file (repeatable; ids must be unique across files)
    --k               cutoff for recall@k and nDCG@k, counted in distinct bills (default 10)
    --json            print the full report (per-query detail included) as JSON
    --mode, --vectors, --ollama-url, --rrf-k, --fuse, --no-identifier-shortcut   as for search
    --sweep-k         hybrid only: comma-separated k values (e.g. 5,10,30,60,200); print a row per
                      value instead of one report. Queries are embedded once and re-fused per value.
    --sweep-weight    hybrid only: the same for --dense-weight (e.g. 1,1.5,2,3,5)
    --mode govbot     score the Rust port instead: runs '<--govbot> query passages' per query over
                      --govbot-dir (after 'govbot index bills' there), searching --jurisdictions
    --ignore-scope    a gold query may be scoped to one jurisdiction (results from others are set
                      aside before scoring); this scores it against every jurisdiction instead

  gold-seed:
    --govbot-dir      directory containing repos/ (required)
    --jurisdiction    restrict to these locale codes (repeatable; default: every cloned repo)
    --out-identifier  write a self-labeling identifier gold set here (JSONL)
    --out-title       write a self-labeling unique-title gold set here (JSONL)
    --max             cap on queries per gold set, evenly sampled (default 300)

  gold-subjects:
    list mode (no --queries): print subjects with between --min and --max bills (default
    5 and 15), each with sample bill titles, to help write a query phrasing per subject.
    build mode (--queries + --out): read tab-separated lines "subject<TAB>category<TAB>text"
    ('#' lines and blanks ignored) and write a gold set whose relevant bills are every
    indexable bill carrying that subject tag.

  gold-candidates:
    read questions (TSV: id<TAB>category<TAB>text[<TAB>alt wording|alt wording]) and write a
    markdown review file: for each question, the bills found by its text and its alternative
    wordings, in shuffled order, each with a [ ] checkbox for a person to mark. Identifier
    questions come pre-marked. --per-query/--per-pool/--max bound the candidates per question.

  gold-collect:
    read an edited review file back into a gold set. Reports every problem at once (nothing
    marked, a '+' line naming a bill not in the index) and writes nothing until there are none.
    --skip-unlabeled sets aside questions with nothing marked (naming each) so a partly
    labeled file can be collected; without it, an unlabeled question is an error.`)
}

func runIndex(args []string) {
	fs := flag.NewFlagSet("index", flag.ExitOnError)
	govbotDir := fs.String("govbot-dir", "", "directory containing repos/ (required)")
	out := fs.String("out", "", "build a real index and write it here")
	dryRun := fs.Bool("dry-run", false, "discover and classify only; write no index")
	showVersions := fs.Bool("show-versions", false, "print every bill's versions")
	showChunks := fs.Bool("show-chunks", false, "clean + chunk every bill and print chunk stats")
	sampleBill := fs.String("sample-bill", "", "with --show-chunks, print every chunk for this bill identifier")
	targetWords := fs.Int("target-words", 0, "chunk size in words (0 = default)")
	overlapWords := fs.Int("overlap-words", -1, "words shared between neighboring chunks (-1 = default)")
	var jurisdictions stringSliceFlag
	fs.Var(&jurisdictions, "jurisdiction", "restrict to this locale code (repeatable)")
	fs.Parse(args)

	if *govbotDir == "" {
		fmt.Fprintln(os.Stderr, "error: --govbot-dir is required")
		os.Exit(2)
	}
	if *dryRun && *out != "" {
		fmt.Fprintln(os.Stderr, "error: --dry-run and --out are mutually exclusive")
		os.Exit(2)
	}
	if !*dryRun && *out == "" {
		fmt.Fprintln(os.Stderr, "error: pass --out to build a real index, or --dry-run to only report stats")
		os.Exit(2)
	}

	chunkOpts := chunk.DefaultOptions()
	if *targetWords > 0 {
		chunkOpts.TargetWords = *targetWords
		// The default overlap is about 20% of the default target; keep that ratio.
		chunkOpts.OverlapWords = *targetWords * chunk.DefaultOverlapWords / chunk.DefaultTargetWords
	}
	if *overlapWords >= 0 {
		chunkOpts.OverlapWords = *overlapWords
	}

	if !*dryRun {
		runBuild(*govbotDir, jurisdictions, *out, chunkOpts)
		return
	}

	bills, stats, err := corpus.Walk(corpus.WalkOptions{
		GovbotDir:     *govbotDir,
		Jurisdictions: jurisdictions,
	})
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	fmt.Printf("Repos scanned:        %d\n", stats.ReposScanned)
	fmt.Printf("Bills found:          %d\n", stats.BillsFound)
	fmt.Printf("Bills with no usable text: %d\n", stats.BillsWithNoText)
	fmt.Printf("Versions found:       %d\n", stats.VersionsFound)
	fmt.Printf("  of which amendments: %d (excluded from default indexing)\n", stats.AmendmentsFound)
	fmt.Println()
	fmt.Println("Authoritative version chosen, by note:")
	printSortedCounts(stats.AuthoritativeUsed)

	if *showChunks {
		runShowChunks(bills, *sampleBill)
	}

	if *showVersions {
		fmt.Println()
		fmt.Println("--- per-bill versions ---")
		for _, b := range bills {
			auth, ok := b.Authoritative()
			authNote := "(none — no non-amendment version has text)"
			if ok {
				authNote = auth.Note
			}
			fmt.Printf("%s/%s %s  [authoritative: %s]\n", b.Jurisdiction, b.LegislativeSession, b.Identifier, authNote)
			for _, v := range b.Versions {
				marker := " "
				if ok && v.TextPath == auth.TextPath {
					marker = "*"
				}
				kind := "version"
				if v.IsAmendment {
					kind = "amendment"
				}
				fmt.Printf("  %s %-9s %q\n", marker, kind, v.Note)
			}
		}
	}
}

// runBuild walks, cleans, chunks, and indexes the corpus, then persists a
// real, searchable index to disk — the non-dry-run path of `index`.
func runBuild(govbotDir string, jurisdictions []string, out string, chunkOpts chunk.Options) {
	start := time.Now()
	idx, stats, err := index.Build(index.BuildOptions{
		GovbotDir:     govbotDir,
		Jurisdictions: jurisdictions,
		ChunkOptions:  chunkOpts,
	})
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	elapsed := time.Since(start)

	if err := idx.Save(out); err != nil {
		fmt.Fprintf(os.Stderr, "error saving index: %v\n", err)
		os.Exit(1)
	}

	fmt.Printf("Bills indexed:  %d\n", stats.BillsIndexed)
	fmt.Printf("Bills skipped:  %d\n", stats.BillsSkipped)
	fmt.Printf("Chunks indexed: %d\n", stats.ChunksIndexed)
	fmt.Printf("Distinct terms: %d\n", len(idx.Postings))
	fmt.Printf("Avg doc length: %.1f words\n", idx.AvgDocLen)
	fmt.Printf("Build time:     %s\n", elapsed.Round(time.Millisecond))
	fmt.Printf("Index written:  %s\n", out)
}

func runSearch(args []string) {
	fs := flag.NewFlagSet("search", flag.ExitOnError)
	indexPath := fs.String("index", "", "path to an index built with 'govbot-rag index --out' (required)")
	limit := fs.Int("limit", 20, "rows to return")
	mode := fs.String("mode", "bm25", "bm25, dense, or hybrid")
	vectors := fs.String("vectors", "", "with --mode dense or hybrid: the vector file for this index")
	ollamaURL := fs.String("ollama-url", "http://localhost:11434", "with --mode dense or hybrid: Ollama address")
	hf := addHybridFlags(fs)
	fs.Parse(args)

	if *indexPath == "" {
		fmt.Fprintln(os.Stderr, "error: --index is required")
		os.Exit(2)
	}
	queryText := strings.Join(fs.Args(), " ")
	if queryText == "" {
		fmt.Fprintln(os.Stderr, "error: pass a query, e.g. govbot-rag search --index ./index \"rent control\"")
		os.Exit(2)
	}

	idx, err := index.Load(*indexPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
		os.Exit(1)
	}

	var resp search.Response
	switch *mode {
	case "bm25":
		resp = search.Query(idx, queryText, *limit)
	case "dense":
		ds, err := openDense(idx, *vectors, *ollamaURL)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		resp, err = ds.Query(context.Background(), queryText, *limit)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
	case "hybrid":
		opts, err := hf.options()
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(2)
		}
		ds, err := openDense(idx, *vectors, *ollamaURL)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		resp, err = hybrid.New(idx, ds, opts).Query(context.Background(), queryText, *limit)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
	default:
		fmt.Fprintf(os.Stderr, "error: --mode must be bm25, dense, or hybrid, got %q\n", *mode)
		os.Exit(2)
	}

	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	if err := enc.Encode(resp); err != nil {
		fmt.Fprintf(os.Stderr, "error encoding response: %v\n", err)
		os.Exit(1)
	}
}

// runEval scores BM25 search against one or more gold files and prints
// recall@k, MRR, and nDCG@k overall and per query category.
func runEval(args []string) {
	fs := flag.NewFlagSet("eval", flag.ExitOnError)
	indexPath := fs.String("index", "", "path to an index built with 'govbot-rag index --out' (required)")
	k := fs.Int("k", 10, "cutoff for recall@k and nDCG@k, in distinct bills")
	asJSON := fs.Bool("json", false, "print the full report as JSON")
	mode := fs.String("mode", "bm25", "bm25, dense, hybrid or govbot")
	govbotBin := fs.String("govbot", "govbot", "with --mode govbot: the govbot binary to run")
	govbotDir := fs.String("govbot-dir", "", "with --mode govbot: the folder holding repos/ and the index govbot built")
	govbotJurisdictions := fs.String("jurisdictions", "ca,il,usa,wy", "with --mode govbot: jurisdictions to search; the order breaks score ties, and the Go index holds repos in name order")
	vectors := fs.String("vectors", "", "with --mode dense: the vector file for this index")
	ollamaURL := fs.String("ollama-url", "http://localhost:11434", "with --mode dense: Ollama address")
	hfe := addHybridFlags(fs)
	sweepK := fs.String("sweep-k", "", "hybrid only: comma-separated k values to compare")
	sweepWeight := fs.String("sweep-weight", "", "hybrid only: comma-separated dense weights to compare")
	ignoreScope := fs.Bool("ignore-scope", false, "score queries against results from every jurisdiction, ignoring per-query scopes")
	var goldPaths stringSliceFlag
	fs.Var(&goldPaths, "gold", "gold-set JSONL file (repeatable)")
	fs.Parse(args)

	if len(goldPaths) == 0 || (*indexPath == "" && *mode != "govbot") || (*mode == "govbot" && *govbotDir == "") {
		fmt.Fprintln(os.Stderr, "error: at least one --gold is required, and --index (or, with --mode govbot, --govbot-dir)")
		os.Exit(2)
	}
	if *k < 1 {
		fmt.Fprintln(os.Stderr, "error: --k must be at least 1")
		os.Exit(2)
	}

	gold, err := eval.LoadGold(goldPaths...)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading gold set: %v\n", err)
		os.Exit(1)
	}
	if *ignoreScope {
		for i := range gold {
			gold[i].Jurisdiction = ""
		}
	}
	// The Go index is loaded only for the Go searchers: govbot reads its own.
	var idx *index.Index
	if *mode != "govbot" {
		idx, err = index.Load(*indexPath)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
			os.Exit(1)
		}
	}

	var searcher eval.Searcher
	switch *mode {
	case "govbot":
		searcher = eval.GovbotSearcher(*govbotBin, *govbotDir, strings.Split(*govbotJurisdictions, ","), eval.DefaultChunkDepth)
	case "bm25":
		searcher = eval.BM25Searcher(idx, eval.DefaultChunkDepth)
	case "dense":
		ds, err := openDense(idx, *vectors, *ollamaURL)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		searcher = eval.DenseSearcher(ds, eval.DefaultChunkDepth)
	case "hybrid":
		opts, err := hfe.options()
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(2)
		}
		ds, err := openDense(idx, *vectors, *ollamaURL)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		base := hybrid.New(idx, ds, opts)
		if *sweepK != "" || *sweepWeight != "" {
			runSweep(gold, base, opts, *sweepK, *sweepWeight, *k)
			return
		}
		searcher = eval.HybridSearcher(base, eval.DefaultChunkDepth)
	default:
		fmt.Fprintf(os.Stderr, "error: --mode must be bm25, dense, hybrid or govbot, got %q\n", *mode)
		os.Exit(2)
	}
	if *sweepK != "" || *sweepWeight != "" {
		fmt.Fprintln(os.Stderr, "error: --sweep-k and --sweep-weight apply to --mode hybrid only")
		os.Exit(2)
	}
	rep, err := eval.Run(gold, searcher, *k)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	if *asJSON {
		enc := json.NewEncoder(os.Stdout)
		enc.SetIndent("", "  ")
		if err := enc.Encode(rep); err != nil {
			fmt.Fprintf(os.Stderr, "error encoding report: %v\n", err)
			os.Exit(1)
		}
		return
	}

	fmt.Printf("%s, k=%d, %d queries (%d scored, offtopic excluded from overall)\n\n",
		strings.ToUpper(*mode), rep.K, len(rep.PerQuery), rep.Overall.Queries)
	fmt.Printf("%-12s %7s %9s %7s %9s\n", "category", "queries", fmt.Sprintf("recall@%d", rep.K), "MRR", fmt.Sprintf("nDCG@%d", rep.K))
	for _, cat := range rep.Categories() {
		a := rep.ByCategory[cat]
		if cat == eval.CategoryOffTopic {
			continue
		}
		fmt.Printf("%-12s %7d %9.4f %7.4f %9.4f\n", cat, a.Queries, a.Recall, a.MRR, a.NDCG)
	}
	fmt.Printf("%-12s %7d %9.4f %7.4f %9.4f\n", "OVERALL", rep.Overall.Queries, rep.Overall.Recall, rep.Overall.MRR, rep.Overall.NDCG)

	if off, ok := rep.ByCategory[eval.CategoryOffTopic]; ok {
		fmt.Printf("\nOff-topic queries (%d): top score min %.2f / mean %.2f / max %.2f\n",
			off.Queries, off.TopScoreMin, off.TopScoreMean, off.TopScoreMax)
	}
}

// runGoldSeed writes two self-labeling gold sets — see eval.SeedIdentifierQueries
// and eval.SeedTitleQueries for why these need no human labeling: a bill's own
// id or unique title has exactly one correct answer, by construction.
func runGoldSeed(args []string) {
	fs := flag.NewFlagSet("gold-seed", flag.ExitOnError)
	govbotDir := fs.String("govbot-dir", "", "directory containing repos/ (required)")
	outIdentifier := fs.String("out-identifier", "", "write the identifier gold set here (required)")
	outTitle := fs.String("out-title", "", "write the title gold set here (required)")
	max := fs.Int("max", 300, "cap on queries per gold set, evenly sampled")
	var jurisdictions stringSliceFlag
	fs.Var(&jurisdictions, "jurisdiction", "restrict to this locale code (repeatable)")
	fs.Parse(args)

	if *govbotDir == "" || *outIdentifier == "" || *outTitle == "" {
		fmt.Fprintln(os.Stderr, "error: --govbot-dir, --out-identifier, and --out-title are all required")
		os.Exit(2)
	}

	bills, _, err := corpus.Walk(corpus.WalkOptions{GovbotDir: *govbotDir, Jurisdictions: jurisdictions})
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	idQueries := eval.SeedIdentifierQueries(bills, *max)
	if err := writeGoldFile(*outIdentifier, idQueries); err != nil {
		fmt.Fprintf(os.Stderr, "error writing %s: %v\n", *outIdentifier, err)
		os.Exit(1)
	}
	titleQueries := eval.SeedTitleQueries(bills, *max)
	if err := writeGoldFile(*outTitle, titleQueries); err != nil {
		fmt.Fprintf(os.Stderr, "error writing %s: %v\n", *outTitle, err)
		os.Exit(1)
	}

	fmt.Printf("Bills walked:        %d\n", len(bills))
	fmt.Printf("Identifier queries:  %d -> %s\n", len(idQueries), *outIdentifier)
	fmt.Printf("Title queries:       %d -> %s\n", len(titleQueries), *outTitle)
}

// runGoldSubjects supports building a gold set from jurisdiction-assigned
// subject tags. Tags can't be used as query text (California's are
// space-stripped, e.g. "Planningandzoninglaw"), so a person writes the
// wording; the tag only decides which bills are correct answers.
func runGoldSubjects(args []string) {
	fs := flag.NewFlagSet("gold-subjects", flag.ExitOnError)
	govbotDir := fs.String("govbot-dir", "", "directory containing repos/ (required)")
	minBills := fs.Int("min", 5, "list mode: fewest bills a subject may have")
	maxBills := fs.Int("max", 15, "list mode: most bills a subject may have")
	samples := fs.Int("samples", 3, "list mode: sample bill titles shown per subject")
	queriesPath := fs.String("queries", "", "build mode: TSV of subject<TAB>category<TAB>text")
	out := fs.String("out", "", "build mode: write the gold set here")
	var jurisdictions stringSliceFlag
	fs.Var(&jurisdictions, "jurisdiction", "locale code to read (repeatable; required)")
	fs.Parse(args)

	if *govbotDir == "" || len(jurisdictions) == 0 {
		fmt.Fprintln(os.Stderr, "error: --govbot-dir and at least one --jurisdiction are required")
		os.Exit(2)
	}
	if (*queriesPath == "") != (*out == "") {
		fmt.Fprintln(os.Stderr, "error: --queries and --out go together (build mode)")
		os.Exit(2)
	}

	bills, _, err := corpus.Walk(corpus.WalkOptions{GovbotDir: *govbotDir, Jurisdictions: jurisdictions})
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	if *queriesPath == "" {
		stats := eval.ListSubjects(bills, *minBills, *maxBills)
		fmt.Printf("%d subjects with %d-%d bills\n\n", len(stats), *minBills, *maxBills)
		for _, s := range stats {
			fmt.Printf("%3d  %s\n", len(s.Bills), s.Subject)
			for i, b := range s.Bills {
				if i >= *samples {
					break
				}
				fmt.Printf("       %s: %s\n", b.Identifier, b.Title)
			}
		}
		return
	}

	phrasings, err := readSubjectPhrasings(*queriesPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error reading %s: %v\n", *queriesPath, err)
		os.Exit(1)
	}
	queries, err := eval.SeedSubjectQueries(bills, phrasings)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	if err := writeGoldFile(*out, queries); err != nil {
		fmt.Fprintf(os.Stderr, "error writing %s: %v\n", *out, err)
		os.Exit(1)
	}
	total := 0
	for _, q := range queries {
		total += len(q.Relevant)
	}
	fmt.Printf("Wrote %d queries (%d relevant bills in total) -> %s\n", len(queries), total, *out)
}

// readSubjectPhrasings parses "subject<TAB>category<TAB>text" lines,
// skipping blank lines and '#' comments.
func readSubjectPhrasings(path string) ([]eval.SubjectPhrasing, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	var out []eval.SubjectPhrasing
	for i, line := range strings.Split(string(raw), "\n") {
		line = strings.TrimSpace(line)
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		cols := strings.SplitN(line, "\t", 3)
		if len(cols) != 3 {
			return nil, fmt.Errorf("line %d: want subject<TAB>category<TAB>text, got %q", i+1, line)
		}
		out = append(out, eval.SubjectPhrasing{
			Subject:  strings.TrimSpace(cols[0]),
			Category: strings.TrimSpace(cols[1]),
			Text:     strings.TrimSpace(cols[2]),
		})
	}
	return out, nil
}

// runEmbed builds the vector file for an index. The work is in dense.Build; this
// loads the index, connects to Ollama, reports progress, and turns Ctrl-C into a
// clean stop, since a run takes about an hour.
func runEmbed(args []string) {
	fs := flag.NewFlagSet("embed", flag.ExitOnError)
	indexPath := fs.String("index", "", "the index to embed (required)")
	out := fs.String("out", "", "the vector file to write (required)")
	resume := fs.Bool("resume", false, "continue an existing --out")
	limit := fs.Int("limit", 0, "stop after this many new documents (0 = all)")
	model := fs.String("model", "all-minilm", "Ollama model")
	url := fs.String("ollama-url", "http://localhost:11434", "Ollama address")
	batch := fs.Int("batch", 64, "texts per request")
	fs.Parse(args)

	if *indexPath == "" || *out == "" {
		fmt.Fprintln(os.Stderr, "error: --index and --out are required")
		os.Exit(2)
	}

	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	fmt.Fprintf(os.Stderr, "loading %s ...\n", *indexPath)
	idx, err := index.Load(*indexPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
		os.Exit(1)
	}
	emb, err := embed.NewOllama(ctx, embed.OllamaOptions{BaseURL: *url, Model: *model, BatchSize: *batch})
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	fmt.Fprintf(os.Stderr, "%d documents, model %s (%d numbers per vector)\n", len(idx.Docs), emb.Model(), emb.Dim())

	lastPrint := time.Time{}
	report, err := dense.Build(ctx, idx, emb, dense.BuildOptions{
		OutPath: *out,
		Resume:  *resume,
		Limit:   *limit,
		Progress: func(p dense.Progress) {
			if time.Since(lastPrint) < 10*time.Second && p.Done < p.Total {
				return
			}
			lastPrint = time.Now()
			eta := "?"
			if p.Rate > 0 {
				eta = (time.Duration(float64(p.Total-p.Done)/p.Rate) * time.Second).Round(time.Minute).String()
			}
			fmt.Fprintf(os.Stderr, "%9d / %d (%4.1f%%)  %4.0f docs/s  about %s left  cut to fit: %d\n",
				p.Done, p.Total, 100*float64(p.Done)/float64(p.Total), p.Rate, eta, p.Truncated)
		},
	})

	fmt.Printf("Documents:        %d\n", report.Total)
	fmt.Printf("Already had:      %d\n", report.AlreadyDone)
	fmt.Printf("Embedded now:     %d\n", report.Embedded)
	fmt.Printf("Cut to fit model: %d (%.2f%% of the store; their vectors describe only the start of the text)\n",
		report.Truncated, pct(report.Truncated, report.AlreadyDone+report.Embedded))
	fmt.Printf("Time:             %s\n", report.Elapsed.Round(time.Second))
	if err != nil {
		if ctx.Err() != nil {
			fmt.Fprintf(os.Stderr, "\nstopped. Everything saved so far is safe; continue with the same command plus --resume.\n")
			os.Exit(130)
		}
		fmt.Fprintf(os.Stderr, "\nerror: %v\n", err)
		os.Exit(1)
	}
	if report.AlreadyDone+report.Embedded < report.Total {
		fmt.Printf("Incomplete:       %d documents still have no vector (--limit was used)\n", report.Total-report.AlreadyDone-report.Embedded)
	}
	fmt.Printf("Vectors written:  %s\n", *out)
}

// runGoldCandidates pools candidate bills for each hand-written question and
// writes the review file a person marks up. See eval.PoolCandidates for how
// candidates are chosen and why they are shuffled.
func runGoldCandidates(args []string) {
	fs := flag.NewFlagSet("gold-candidates", flag.ExitOnError)
	indexPath := fs.String("index", "", "path to an index (required)")
	questionsPath := fs.String("questions", "", "questions TSV (required)")
	out := fs.String("out", "", "write the review file here (required)")
	perQuery := fs.Int("per-query", 8, "bills to take from the question's own text")
	perPool := fs.Int("per-pool", 4, "new bills to take from each alternative wording")
	maxTotal := fs.Int("max", 15, "most candidates shown per question")
	fs.Parse(args)

	if *indexPath == "" || *questionsPath == "" || *out == "" {
		fmt.Fprintln(os.Stderr, "error: --index, --questions, and --out are required")
		os.Exit(2)
	}
	questions, err := eval.LoadQuestions(*questionsPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	idx, err := index.Load(*indexPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
		os.Exit(1)
	}

	searcher := eval.BM25Searcher(idx, eval.DefaultChunkDepth)
	var pooled []eval.Pooled
	for _, q := range questions {
		cands, err := eval.PoolCandidates(searcher, q, *perQuery, *perPool, *maxTotal)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		p := eval.Pooled{Question: q, Candidates: cands}
		if q.Category == eval.CategoryIdentifier {
			// Pre-mark only when the search really resolved it as an identifier
			// lookup; otherwise the "answer" is just whatever BM25 returned.
			if search.Query(idx, q.Text, eval.DefaultChunkDepth).Query.Mode == "identifier" {
				p.AutoLabeled = true
			} else {
				fmt.Fprintf(os.Stderr, "warning: %s (%q) did not resolve as an identifier; not pre-marked\n", q.ID, q.Text)
			}
		}
		pooled = append(pooled, p)
	}
	if err := os.WriteFile(*out, []byte(eval.RenderReview(pooled)), 0o644); err != nil {
		fmt.Fprintf(os.Stderr, "error writing %s: %v\n", *out, err)
		os.Exit(1)
	}
	total := 0
	for _, p := range pooled {
		total += len(p.Candidates)
	}
	fmt.Printf("Wrote %d questions, %d candidates to judge -> %s\n", len(pooled), total, *out)
}

// runGoldCollect turns an edited review file into a gold set. Every bill a
// person marked or added is checked against the index, and every problem is
// reported together before anything is written.
func runGoldCollect(args []string) {
	fs := flag.NewFlagSet("gold-collect", flag.ExitOnError)
	indexPath := fs.String("index", "", "path to an index, to check bills exist (required)")
	reviewPath := fs.String("review", "", "the edited review file (required)")
	out := fs.String("out", "", "write the gold set here (required)")
	skipUnlabeled := fs.Bool("skip-unlabeled", false, "set aside questions with nothing marked (listed) instead of refusing")
	fs.Parse(args)

	if *indexPath == "" || *reviewPath == "" || *out == "" {
		fmt.Fprintln(os.Stderr, "error: --index, --review, and --out are required")
		os.Exit(2)
	}
	raw, err := os.ReadFile(*reviewPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}
	idx, err := index.Load(*indexPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
		os.Exit(1)
	}
	known := make(map[string]bool)
	for _, d := range idx.Docs {
		known[eval.BillKey(d.Jurisdiction, d.Session, d.BillID)] = true
	}

	queries, problems := eval.ParseReview(string(raw), func(b eval.BillRef) bool { return known[b.Key()] })
	if len(problems) > 0 {
		fmt.Fprintf(os.Stderr, "%d problem(s) in %s; nothing written:\n", len(problems), *reviewPath)
		for _, p := range problems {
			fmt.Fprintf(os.Stderr, "  - %s\n", p)
		}
		os.Exit(1)
	}
	if unlabeled := eval.Unlabeled(queries); len(unlabeled) > 0 {
		if !*skipUnlabeled {
			fmt.Fprintf(os.Stderr, "%d question(s) have nothing marked; nothing written:\n", len(unlabeled))
			for _, id := range unlabeled {
				fmt.Fprintf(os.Stderr, "  - %s: mark a bill, add one with '+', or change the category to offtopic\n", id)
			}
			fmt.Fprintln(os.Stderr, "(pass --skip-unlabeled to set these aside and collect the rest)")
			os.Exit(1)
		}
		fmt.Printf("Setting aside %d unlabeled question(s): %s\n", len(unlabeled), strings.Join(unlabeled, " "))
		queries = eval.WithoutUnlabeled(queries)
	}
	if err := writeGoldFile(*out, queries); err != nil {
		fmt.Fprintf(os.Stderr, "error writing %s: %v\n", *out, err)
		os.Exit(1)
	}
	if _, err := eval.LoadGold(*out); err != nil { // the file must satisfy the same rules eval enforces
		fmt.Fprintf(os.Stderr, "error: wrote %s but it fails validation: %v\n", *out, err)
		os.Exit(1)
	}
	counts := map[string]int{}
	relevant := 0
	for _, q := range queries {
		counts[q.Category]++
		relevant += len(q.Relevant)
	}
	fmt.Printf("Wrote %d queries (%d relevant bills) -> %s\n", len(queries), relevant, *out)
	for _, c := range []string{eval.CategoryTopic, eval.CategoryParaphrase, eval.CategoryIdentifier, eval.CategoryOffTopic} {
		fmt.Printf("  %-11s %d\n", c, counts[c])
	}
}

// writeGoldFile writes queries as JSONL, the format eval.LoadGold reads.
func writeGoldFile(path string, queries []eval.Query) error {
	f, err := os.Create(path)
	if err != nil {
		return err
	}
	defer f.Close()
	enc := json.NewEncoder(f)
	for _, q := range queries {
		if err := enc.Encode(q); err != nil {
			return err
		}
	}
	return nil
}

// runSweep scores hybrid search at several values of k, or of the dense weight,
// over the same queries and prints one row per value for each query category.
// Rankings are saved by the searcher, so each query is embedded once however many
// values are tried.
func runSweep(gold []eval.Query, base *hybrid.Searcher, opts hybrid.Options, kList, weightList string, cutoff int) {
	if kList != "" && weightList != "" {
		fmt.Fprintln(os.Stderr, "error: sweep k or the dense weight, not both at once")
		os.Exit(2)
	}
	type point struct {
		label string
		opts  hybrid.Options
	}
	var points []point
	parse := func(list string) []float64 {
		var out []float64
		for _, f := range strings.Split(list, ",") {
			v, err := strconv.ParseFloat(strings.TrimSpace(f), 64)
			if err != nil || v < 0 {
				fmt.Fprintf(os.Stderr, "error: sweep values must be numbers of zero or more, got %q\n", f)
				os.Exit(2)
			}
			out = append(out, v)
		}
		return out
	}
	if kList != "" {
		for _, v := range parse(kList) {
			o := opts
			o.K = int(v)
			points = append(points, point{fmt.Sprintf("k=%-4d", int(v)), o})
		}
	} else {
		for _, v := range parse(weightList) {
			o := opts
			o.DenseWeight = v
			points = append(points, point{fmt.Sprintf("w=%-4g", v), o})
		}
	}

	reports := make([]eval.Report, len(points))
	for i, p := range points {
		rep, err := eval.Run(gold, eval.HybridSearcher(base.With(p.opts), eval.DefaultChunkDepth), cutoff)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error at %s: %v\n", strings.TrimSpace(p.label), err)
			os.Exit(1)
		}
		reports[i] = rep
	}

	fmt.Printf("HYBRID (%s level, k=%d, dense weight %g unless swept), cutoff @%d, %d queries\n",
		opts.Granularity, opts.K, opts.DenseWeight, cutoff, len(gold))
	for _, cat := range reports[0].Categories() {
		if cat == eval.CategoryOffTopic {
			continue
		}
		fmt.Printf("\n%s\n", cat)
		for i, p := range points {
			a := reports[i].ByCategory[cat]
			fmt.Printf("  %s recall %.3f  MRR %.3f  nDCG %.3f\n", p.label, a.Recall, a.MRR, a.NDCG)
		}
	}
}

// hybridFlags are the options that select and configure hybrid search, shared by
// search and eval.
type hybridFlags struct {
	k          *int
	fuse       *string
	weight     *float64
	noShortcut *bool
}

func addHybridFlags(fs *flag.FlagSet) hybridFlags {
	rec := hybrid.Recommended() // the measured configuration; see its doc comment
	return hybridFlags{
		k:          fs.Int("rrf-k", rec.K, "hybrid: Reciprocal Rank Fusion constant"),
		fuse:       fs.String("fuse", string(rec.Granularity), "hybrid: fuse doc (chunks) or bill"),
		weight:     fs.Float64("dense-weight", rec.DenseWeight, "hybrid: how much the dense search's vote counts against BM25's (1 = equal)"),
		noShortcut: fs.Bool("no-identifier-shortcut", false, "hybrid: do not answer bill identifiers directly"),
	}
}

func (h hybridFlags) options() (hybrid.Options, error) {
	g := hybrid.Granularity(*h.fuse)
	if g != hybrid.DocLevel && g != hybrid.BillLevel {
		return hybrid.Options{}, fmt.Errorf("--fuse must be doc or bill, got %q", *h.fuse)
	}
	if *h.k < 0 {
		return hybrid.Options{}, fmt.Errorf("--rrf-k must not be negative")
	}
	if *h.weight < 0 {
		return hybrid.Options{}, fmt.Errorf("--dense-weight must not be negative")
	}
	return hybrid.Options{K: *h.k, Granularity: g, DenseWeight: *h.weight, NoIdentifierShortcut: *h.noShortcut}, nil
}

// openDense loads a vector file and connects to Ollama with the model that made
// the vectors, then checks the vectors belong to idx. Using the store's own model
// name means a query can never be embedded with a different model than the corpus.
func openDense(idx *index.Index, vectorsPath, ollamaURL string) (*dense.Searcher, error) {
	if vectorsPath == "" {
		return nil, fmt.Errorf("--mode dense needs --vectors <file made by 'embed'>")
	}
	store, err := vector.Load(vectorsPath)
	if err != nil {
		return nil, fmt.Errorf("loading vectors: %w", err)
	}
	emb, err := embed.NewOllama(context.Background(), embed.OllamaOptions{BaseURL: ollamaURL, Model: store.Model})
	if err != nil {
		return nil, err
	}
	return dense.NewSearcher(idx, store, emb)
}

// runShowChunks cleans and chunks every bill's authoritative version and
// reports real, measured numbers — not estimates — for chunk count and
// size distribution across the corpus, per the plan's "measured, not
// assumed" standard. With --sample-bill it also prints one bill's chunks
// in full, for eyeballing chunk boundaries against real text.
func runShowChunks(bills []corpus.Bill, sampleBill string) {
	var totalChunks, billsChunked, billsSkipped int
	var totalWords, minWords, maxWords int
	minWords = -1
	sectionLabeled := 0
	numberedDocs := 0

	for _, b := range bills {
		auth, ok := b.Authoritative()
		if !ok {
			billsSkipped++
			continue
		}
		text, report, err := corpus.LoadCleanedText(auth.TextPath)
		if err != nil {
			billsSkipped++
			continue
		}
		if report.NumberedLines {
			numberedDocs++
		}
		chunks := chunk.Split(text, chunk.Identity{
			BillID:       b.Identifier,
			Title:        b.Title,
			Jurisdiction: b.Jurisdiction,
			Session:      b.LegislativeSession,
		}, chunk.Options{})

		billsChunked++
		totalChunks += len(chunks)
		for _, c := range chunks {
			totalWords += c.WordCount
			if minWords == -1 || c.WordCount < minWords {
				minWords = c.WordCount
			}
			if c.WordCount > maxWords {
				maxWords = c.WordCount
			}
			if c.Section != "" {
				sectionLabeled++
			}
		}

		if sampleBill != "" && b.Identifier == sampleBill {
			fmt.Printf("--- chunks for %s (%s), version %q ---\n", b.Identifier, b.Jurisdiction, auth.Note)
			for _, c := range chunks {
				fmt.Printf("\n[chunk %d | %d words | section=%q]\n%s\n", c.Index, c.WordCount, c.Section, c.Text)
			}
		}
	}

	fmt.Println("--- chunking (--show-chunks) ---")
	fmt.Printf("Bills chunked:        %d\n", billsChunked)
	fmt.Printf("Bills skipped (no authoritative text): %d\n", billsSkipped)
	fmt.Printf("Numbered-line-format docs: %d (%.1f%%)\n", numberedDocs, pct(numberedDocs, billsChunked))
	fmt.Printf("Total chunks:         %d\n", totalChunks)
	if billsChunked > 0 {
		fmt.Printf("Chunks per bill (avg): %.1f\n", float64(totalChunks)/float64(billsChunked))
	}
	if totalChunks > 0 {
		fmt.Printf("Chunk size (words):   min=%d avg=%.1f max=%d\n", minWords, float64(totalWords)/float64(totalChunks), maxWords)
		fmt.Printf("Chunks with a section label: %d (%.1f%%)\n", sectionLabeled, pct(sectionLabeled, totalChunks))
	}
}

func pct(n, total int) float64 {
	if total == 0 {
		return 0
	}
	return 100 * float64(n) / float64(total)
}

func printSortedCounts(m map[string]int) {
	type kv struct {
		k string
		v int
	}
	var kvs []kv
	for k, v := range m {
		kvs = append(kvs, kv{k, v})
	}
	sort.Slice(kvs, func(i, j int) bool { return kvs[i].v > kvs[j].v })
	for _, e := range kvs {
		fmt.Printf("  %5d  %s\n", e.v, e.k)
	}
}

// stringSliceFlag implements flag.Value for a repeatable string flag.
type stringSliceFlag []string

func (s *stringSliceFlag) String() string { return fmt.Sprint([]string(*s)) }
func (s *stringSliceFlag) Set(v string) error {
	*s = append(*s, v)
	return nil
}
