package index

import (
	"fmt"
	"path/filepath"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/chunk"
	"github.com/chihacknight/govbot/actions/rag/internal/corpus"
	"github.com/chihacknight/govbot/actions/rag/internal/tokenize"
)

// BuildOptions controls what Build indexes.
type BuildOptions struct {
	GovbotDir     string
	Jurisdictions []string
	ChunkOptions  chunk.Options
}

// BuildStats summarizes what Build did — measured, not estimated, matching
// every other stage of this pipeline (corpus.Stats, the --show-chunks
// report).
type BuildStats struct {
	BillsIndexed  int
	BillsSkipped  int
	ChunksIndexed int
}

// Build walks a govbot-cloned corpus (corpus.Walk), cleans and chunks each
// bill's authoritative version (corpus.LoadCleanedText, chunk.Split), and
// returns a fully populated, finalized Index ready to search.
func Build(opts BuildOptions) (*Index, BuildStats, error) {
	if opts.ChunkOptions == (chunk.Options{}) {
		// Unset means "the documented defaults", overlap included. Passing the
		// zero value straight to chunk.Split would silently mean no overlap.
		opts.ChunkOptions = chunk.DefaultOptions()
	}
	bills, _, err := corpus.Walk(corpus.WalkOptions{
		GovbotDir:     opts.GovbotDir,
		Jurisdictions: opts.Jurisdictions,
	})
	if err != nil {
		return nil, BuildStats{}, fmt.Errorf("walking corpus: %w", err)
	}

	idx := New()
	var stats BuildStats
	// Resolving a repo's HEAD commit is a few file reads — cheap once, but
	// a jurisdiction can have tens of thousands of bills all in the same
	// repo, so it's cached per RepoRoot rather than resolved per bill.
	commits := map[string]string{}

	for _, b := range bills {
		auth, ok := b.Authoritative()
		if !ok {
			stats.BillsSkipped++
			continue
		}

		commit, seen := commits[b.RepoRoot]
		if !seen {
			// A repo whose commit can't be resolved still gets indexed —
			// its citations just carry an empty commit rather than
			// failing the whole build over one repo's git state.
			commit, _ = corpus.HeadCommit(b.RepoRoot)
			commits[b.RepoRoot] = commit
		}

		text, _, err := corpus.LoadCleanedText(auth.TextPath)
		if err != nil {
			stats.BillsSkipped++
			continue
		}

		identity := chunk.Identity{
			BillID:       b.Identifier,
			Title:        b.Title,
			Jurisdiction: b.Jurisdiction,
			Session:      b.LegislativeSession,
		}
		chunks := chunk.Split(text, identity, opts.ChunkOptions)
		repository := filepath.Base(b.RepoRoot)

		// One identity doc per bill, indexed separately from its passages
		// (below). This is what makes a bill's own id/title/jurisdiction
		// searchable at all: a passage's Body never contains them (a
		// well-cleaned bill often strips its own id as repeated page
		// furniture — see search.matchByIdentifier's doc comment), and
		// folding the header into every passage instead was rejected —
		// see the plan's "why not simply tokenize Chunk.Text" section —
		// because repeating it per chunk would inflate that bill's own
		// title terms' document frequency by its chunk count (up to 1,796
		// for the corpus's largest bill), distorting BM25's IDF for
		// everyone, and would let one bill's chunks fill every result slot
		// on a title match. A single short identity doc avoids both: BM25
		// naturally favors a short, focused document over a long passage
		// that merely mentions the same terms once.
		header := identity.Header("")
		idx.AddDoc(Doc{
			Kind:         KindIdentity,
			BillID:       b.Identifier,
			Jurisdiction: b.Jurisdiction,
			Session:      b.LegislativeSession,
			Title:        b.Title,
			Repository:   repository,
			Commit:       commit,
			Path:         auth.TextPath,
			Body:         header,
			WordCount:    len(strings.Fields(header)),
		}, tokenize.Tokenize(header))

		for _, c := range chunks {
			// Tokenize Body, not Text: Text carries the identity header
			// (bill id, title, jurisdiction) prepended for embedding, and
			// scoring that too would double-count the identity terms this
			// bill's dedicated identity doc (above) already carries — see
			// chunk.Chunk's doc comment.
			terms := tokenize.Tokenize(c.Body)
			idx.AddDoc(Doc{
				Kind:         KindPassage,
				BillID:       b.Identifier,
				Jurisdiction: b.Jurisdiction,
				Session:      b.LegislativeSession,
				Title:        b.Title,
				Section:      c.Section,
				Repository:   repository,
				Commit:       commit,
				Path:         auth.TextPath,
				Body:         c.Body,
				WordCount:    c.WordCount,
			}, terms)
			stats.ChunksIndexed++
		}
		stats.BillsIndexed++
	}

	idx.Finalize()
	return idx, stats, nil
}
