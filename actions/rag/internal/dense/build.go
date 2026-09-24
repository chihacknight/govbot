// Package dense builds and searches the meaning-based half of retrieval: a
// vector for every indexed document, and a nearest-neighbor search over them.
package dense

import (
	"context"
	"errors"
	"fmt"
	"os"
	"time"

	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// DefaultBlockSize is how many documents are embedded between saves. Measured
// on real data, embedding runs at 40 to 340 documents a second depending on how
// many chunks overflow the model, so 512 is a few seconds to about ten of work:
// small enough that stopping a run loses little, large enough that the per-block
// overhead (12 bytes and one write) is nothing.
const DefaultBlockSize = 512

// BuildOptions controls Build.
type BuildOptions struct {
	// OutPath is the vector store file to write.
	OutPath string

	// Resume continues an existing OutPath instead of refusing to touch it.
	Resume bool

	// BlockSize is documents per save; zero means DefaultBlockSize.
	BlockSize int

	// Limit stops after this many newly embedded documents. Zero means all.
	// It exists for trial runs; a store built with a limit is incomplete.
	Limit int

	// Progress, if set, is called after every saved block.
	Progress func(Progress)
}

// Progress is a snapshot of a run.
type Progress struct {
	Done      int // documents with a vector, including those from an earlier run
	Total     int // documents in the index
	Truncated int // documents whose text was cut to fit the model
	Elapsed   time.Duration
	Rate      float64 // documents per second, this run only
}

// Report is the outcome of a run.
type Report struct {
	Total       int // documents in the index
	AlreadyDone int // had a vector before this run
	Embedded    int // embedded by this run
	Truncated   int // documents with a cut text, across all runs of this store
	Elapsed     time.Duration
}

// Build embeds every document of idx that does not have a vector yet and
// saves them to opts.OutPath in blocks, so the run can be stopped and resumed.
//
// It refuses to overwrite an existing store unless opts.Resume is set, and a
// resumed store must have been built by the same model against the same index
// (see vector.Manifest); otherwise nothing is touched. Cancelling ctx stops the
// run cleanly: every completed block is already on disk.
func Build(ctx context.Context, idx *index.Index, emb embed.Embedder, opts BuildOptions) (Report, error) {
	start := time.Now()
	blockSize := opts.BlockSize
	if blockSize <= 0 {
		blockSize = DefaultBlockSize
	}
	manifest := vector.Manifest{Model: emb.Model(), Dim: emb.Dim(), IndexFingerprint: idx.Fingerprint()}

	var (
		w        *vector.Writer
		existing *vector.Store
		err      error
	)
	if _, statErr := os.Stat(opts.OutPath); statErr == nil {
		if !opts.Resume {
			return Report{}, fmt.Errorf("%s already exists; pass --resume to continue it, or choose another path", opts.OutPath)
		}
		w, existing, err = vector.OpenAppend(opts.OutPath, manifest)
		if errors.Is(err, vector.ErrMismatch) {
			return Report{}, fmt.Errorf("cannot resume: %w\n(the store was built by a different model, or from a different index; embed into a new file)", err)
		}
	} else {
		w, err = vector.Create(opts.OutPath, manifest)
	}
	if err != nil {
		return Report{}, err
	}
	have := make(map[int32]bool)
	truncatedBefore := 0
	if existing != nil {
		for _, id := range existing.DocIDs {
			have[id] = true
		}
		truncatedBefore = len(existing.Truncated)
	}
	var todo []int32
	for i := range idx.Docs {
		if !have[int32(i)] {
			todo = append(todo, int32(i))
		}
	}
	if opts.Limit > 0 && len(todo) > opts.Limit {
		todo = todo[:opts.Limit]
	}

	report := Report{Total: len(idx.Docs), AlreadyDone: len(have), Truncated: truncatedBefore}
	finish := func() Report { report.Elapsed = time.Since(start); return report }
	fail := func(err error) (Report, error) { // stop, keeping every block already saved
		w.Close()
		return finish(), err
	}

	for lo := 0; lo < len(todo); lo += blockSize {
		hi := lo + blockSize
		if hi > len(todo) {
			hi = len(todo)
		}
		ids := todo[lo:hi]
		texts := make([]string, len(ids))
		for i, id := range ids {
			texts[i] = idx.Docs[id].EmbedText()
		}

		res, err := emb.Embed(ctx, texts)
		if err != nil {
			return fail(fmt.Errorf("embedding documents %d-%d: %w", ids[0], ids[len(ids)-1], err))
		}
		cut := make([]int32, len(res.Truncated))
		for i, pos := range res.Truncated {
			cut[i] = ids[pos]
		}
		if err := w.Append(ids, res.Vectors, cut); err != nil {
			return fail(fmt.Errorf("saving block: %w", err))
		}
		report.Embedded += len(ids)
		report.Truncated += len(cut)

		if opts.Progress != nil {
			elapsed := time.Since(start)
			opts.Progress(Progress{
				Done:      report.AlreadyDone + report.Embedded,
				Total:     report.Total,
				Truncated: report.Truncated,
				Elapsed:   elapsed,
				Rate:      float64(report.Embedded) / elapsed.Seconds(),
			})
		}
	}
	// Close syncs to disk; a failure here means the tail of the run may not be safe.
	if err := w.Close(); err != nil {
		return finish(), fmt.Errorf("finishing %s: %w", opts.OutPath, err)
	}
	return finish(), nil
}
