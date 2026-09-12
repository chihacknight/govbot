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
	"flag"
	"fmt"
	"os"
	"sort"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
)

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}

	switch os.Args[1] {
	case "index":
		runIndex(os.Args[2:])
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
  govbot-rag index --govbot-dir <dir> [--jurisdiction <locale>]... [--dry-run] [--show-versions]

    --govbot-dir      directory passed to 'govbot clone --govbot-dir' (contains repos/)
    --jurisdiction    restrict to these locale codes, e.g. --jurisdiction il --jurisdiction usa
                      (repeatable; default: every cloned repo)
    --dry-run         discover and classify bills; print stats; write nothing
    --show-versions   with --dry-run, also list every bill's versions and which was chosen
    --show-chunks     with --dry-run, also clean + chunk every bill and print chunk stats`)
}

func runIndex(args []string) {
	fs := flag.NewFlagSet("index", flag.ExitOnError)
	govbotDir := fs.String("govbot-dir", "", "directory containing repos/ (required)")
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
	if !*dryRun {
		fmt.Fprintln(os.Stderr, "error: only --dry-run is implemented so far (Phase 1)")
		os.Exit(2)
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
