// Package vector stores one embedding per indexed document and finds the ones
// nearest a query by exact cosine similarity.
//
// Exact means every stored vector is compared. At about a million 384-number
// vectors that is roughly 400 million multiply-adds per query, spread across
// the machine's cores, so there is no need for an approximate index yet, and
// no approximation error to muddy the eval.
package vector

import (
	"container/heap"
	"errors"
	"fmt"
	"runtime"
	"sort"
	"sync"
)

// Manifest says what a store's vectors are and what they belong to. It is
// written once when the store is created.
type Manifest struct {
	// Model is the embedding model. Vectors from two models are not
	// comparable, so a store is only searched with the model that built it.
	Model string `json:"model"`

	// Dim is the length of every vector.
	Dim int `json:"dim"`

	// IndexFingerprint identifies the BM25 index whose document numbers the
	// vectors are keyed by (index.Index.Fingerprint). Rebuild that index with
	// different chunking and its document numbers shift, so vectors built
	// against the old one would each point at the wrong text.
	IndexFingerprint string `json:"index_fingerprint"`
}

// Store holds unit-length vectors, one row per embedded document.
type Store struct {
	Manifest

	// DocIDs[i] is the index document that row i belongs to.
	DocIDs []int32

	// Truncated lists documents whose text was over the model's input limit
	// and was cut before embedding, so their vector describes only the start.
	Truncated []int32

	// PartialTail is true if the file ended in a half-written block (a run
	// that stopped mid-write). The complete blocks before it are still used.
	PartialTail bool

	vecs []float32 // row-major, len(DocIDs)*Dim
}

// Len is the number of vectors stored.
func (s *Store) Len() int { return len(s.DocIDs) }

// Hit is one search result: a document and its cosine similarity to the query.
type Hit struct {
	DocID int
	Score float32
}

// better reports whether a ranks ahead of b: higher score first, and on equal
// scores the lower document number, so results are the same on every run.
func better(a, b Hit) bool {
	if a.Score != b.Score {
		return a.Score > b.Score
	}
	return a.DocID < b.DocID
}

// TopK returns the k stored documents most similar to query, best first.
// query must have length Dim and be unit length; because the stored vectors
// are also unit length, cosine similarity is just their dot product.
func (s *Store) TopK(query []float32, k int) ([]Hit, error) {
	return s.topK(query, k, runtime.NumCPU())
}

func (s *Store) topK(query []float32, k, workers int) ([]Hit, error) {
	if len(query) != s.Dim {
		return nil, fmt.Errorf("query has length %d, store vectors have length %d", len(query), s.Dim)
	}
	if k <= 0 || s.Len() == 0 {
		return nil, nil
	}
	if workers < 1 {
		workers = 1
	}
	if workers > s.Len() {
		workers = s.Len()
	}

	// Each worker scans its own slice of rows and keeps its own best k; the
	// best k overall are among the workers' best k, so merging them is exact.
	partial := make([][]Hit, workers)
	var wg sync.WaitGroup
	per := (s.Len() + workers - 1) / workers
	for w := 0; w < workers; w++ {
		lo, hi := w*per, (w+1)*per
		if hi > s.Len() {
			hi = s.Len()
		}
		wg.Add(1)
		go func(w, lo, hi int) {
			defer wg.Done()
			partial[w] = s.scan(query, k, lo, hi)
		}(w, lo, hi)
	}
	wg.Wait()

	var all []Hit
	for _, p := range partial {
		all = append(all, p...)
	}
	sort.Slice(all, func(i, j int) bool { return better(all[i], all[j]) })
	if len(all) > k {
		all = all[:k]
	}
	return all, nil
}

// scan returns the best k of rows [lo, hi).
func (s *Store) scan(query []float32, k, lo, hi int) []Hit {
	h := &worstFirst{}
	for row := lo; row < hi; row++ {
		hit := Hit{DocID: int(s.DocIDs[row]), Score: dot(query, s.vecs[row*s.Dim:(row+1)*s.Dim])}
		switch {
		case h.Len() < k:
			heap.Push(h, hit)
		case better(hit, (*h)[0]):
			(*h)[0] = hit
			heap.Fix(h, 0)
		}
	}
	return *h
}

// worstFirst is a heap with the current worst of the kept hits at the top, so
// a new hit only has to beat that one to earn a place.
type worstFirst []Hit

func (h worstFirst) Len() int           { return len(h) }
func (h worstFirst) Less(i, j int) bool { return better(h[j], h[i]) }
func (h worstFirst) Swap(i, j int)      { h[i], h[j] = h[j], h[i] }
func (h *worstFirst) Push(x any)        { *h = append(*h, x.(Hit)) }
func (h *worstFirst) Pop() any {
	old := *h
	x := old[len(old)-1]
	*h = old[:len(old)-1]
	return x
}

// dot is the inner product of two equal-length vectors. Four running sums let
// the CPU work on independent additions instead of waiting on one.
func dot(a, b []float32) float32 {
	var s0, s1, s2, s3 float32
	i := 0
	for ; i+4 <= len(a); i += 4 {
		s0 += a[i] * b[i]
		s1 += a[i+1] * b[i+1]
		s2 += a[i+2] * b[i+2]
		s3 += a[i+3] * b[i+3]
	}
	for ; i < len(a); i++ {
		s0 += a[i] * b[i]
	}
	return s0 + s1 + s2 + s3
}

// ErrMismatch is returned when a store does not belong with the model or
// index it is being used with.
var ErrMismatch = errors.New("vector store does not match")
