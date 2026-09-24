package embed

import (
	"context"
	"fmt"
	"hash/fnv"
	"strings"
)

// Fake is a deterministic Embedder for tests: it hashes each word into one of
// Dim buckets and normalizes, so two texts sharing words get a high cosine.
// It needs no model and no server. It is not a meaning model, and nothing
// outside tests should use it.
type Fake struct{ dim int }

// NewFake returns a Fake with vectors of length dim.
func NewFake(dim int) *Fake { return &Fake{dim: dim} }

func (f *Fake) Model() string { return "fake" }
func (f *Fake) Dim() int      { return f.dim }

func (f *Fake) Embed(_ context.Context, texts []string) (Result, error) {
	res := Result{Vectors: make([][]float32, len(texts))}
	for i, t := range texts {
		words := strings.Fields(strings.ToLower(t))
		if len(words) == 0 {
			return Result{}, fmt.Errorf("embed: text %d is empty", i)
		}
		v := make([]float32, f.dim)
		for _, w := range words {
			h := fnv.New32a()
			h.Write([]byte(w))
			v[h.Sum32()%uint32(f.dim)]++
		}
		if err := normalize(v); err != nil {
			return Result{}, err
		}
		res.Vectors[i] = v
	}
	return res, nil
}
