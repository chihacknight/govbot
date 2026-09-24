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
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"sort"
	"strings"
	"time"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
	"github.com/chihacknight/govbot/actions/rag/internal/eval"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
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
  govbot-rag search --index <path> "<query>" [--limit N]
  govbot-rag eval --index <path> --gold <file.jsonl>... [--k N] [--json]
  govbot-rag gold-seed --govbot-dir <dir> [--jurisdiction <locale>]... \
                        --out-identifier <file.jsonl> --out-title <file.jsonl> [--max N]

  index:
    --govbot-dir      directory passed to 'govbot clone --govbot-dir' (contains repos/)
    --jurisdiction    restrict to these locale codes, e.g. --jurisdiction il --jurisdiction usa
                      (repeatable; default: every cloned repo)
    --out             build a real, searchable index and write it here
    --dry-run         discover and classify bills; print stats; write nothing (mutually
                      exclusive with --out)
    --show-versions   with --dry-run, also list every bill's versions and which was chosen
    --show-chunks     with --dry-run, also clean + chunk every bill and print chunk stats

  search:
    --index           path to an index built with 'govbot-rag index --out'
    --limit           rows to return (default 20)

  eval:
    --index           path to an index built with 'govbot-rag index --out'
    --gold            gold-set JSONL file (repeatable; ids must be unique across files)
    --k               cutoff for recall@k and nDCG@k, counted in distinct bills (default 10)
    --json            print the full report (per-query detail included) as JSON

  gold-seed:
    --govbot-dir      directory containing repos/ (required)
    --jurisdiction    restrict to these locale codes (repeatable; default: every cloned repo)
    --out-identifier  write a self-labeling identifier gold set here (JSONL)
    --out-title       write a self-labeling unique-title gold set here (JSONL)
    --max             cap on queries per gold set, evenly sampled (default 300)`)
}

func runIndex(args []string) {
	fs := flag.NewFlagSet("index", flag.ExitOnError)
	govbotDir := fs.String("govbot-dir", "", "directory containing repos/ (required)")
	out := fs.String("out", "", "build a real index and write it here")
	dryRun := fs.Bool("dry-run", false, "discover and classify only; write no index")
	showVersions := fs.Bool("show-versions", false, "print every bill's versions")
	showChunks := fs.Bool("show-chunks", false, "clean + chunk every bill and print chunk stats")
	sampleBill := fs.String("sample-bill", "", "with --show-chunks, print every chunk for this bill identifier")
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

	if !*dryRun {
		runBuild(*govbotDir, jurisdictions, *out)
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
func runBuild(govbotDir string, jurisdictions []string, out string) {
	start := time.Now()
	idx, stats, err := index.Build(index.BuildOptions{
		GovbotDir:     govbotDir,
		Jurisdictions: jurisdictions,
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

	resp := search.Query(idx, queryText, *limit)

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
	var goldPaths stringSliceFlag
	fs.Var(&goldPaths, "gold", "gold-set JSONL file (repeatable)")
	fs.Parse(args)

	if *indexPath == "" || len(goldPaths) == 0 {
		fmt.Fprintln(os.Stderr, "error: --index and at least one --gold are required")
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
	idx, err := index.Load(*indexPath)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error loading index: %v\n", err)
		os.Exit(1)
	}

	rep := eval.Run(gold, eval.BM25Searcher(idx, eval.DefaultChunkDepth), *k)

	if *asJSON {
		enc := json.NewEncoder(os.Stdout)
		enc.SetIndent("", "  ")
		if err := enc.Encode(rep); err != nil {
			fmt.Fprintf(os.Stderr, "error encoding report: %v\n", err)
			os.Exit(1)
		}
		return
	}

	fmt.Printf("BM25 baseline, k=%d, %d queries (%d scored, offtopic excluded from overall)\n\n",
		rep.K, len(rep.PerQuery), rep.Overall.Queries)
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
		fmt.Printf("\nOff-topic queries (%d): top BM25 score min %.2f / mean %.2f / max %.2f\n",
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
