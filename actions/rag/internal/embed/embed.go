// Package embed turns text into vectors, so meaning can be compared by
// geometry: texts about the same thing land close together.
//
// The rest of the pipeline only sees the Embedder interface, so the model
// can be swapped without touching the vector store or search.
package embed

import "context"

// Embedder converts texts to vectors.
type Embedder interface {
	// Embed returns one vector per text, in the same order. Every vector has
	// length Dim() and is scaled to length 1, so cosine similarity is a plain
	// dot product.
	//
	// A text longer than the model's input limit is cut short. That loses its
	// tail, so it is never silent: the cut texts are listed in Result.Truncated.
	Embed(ctx context.Context, texts []string) (Result, error)

	// Model names the model. A vector store records it, and refuses to be
	// searched with a different one, because vectors from two models are not
	// comparable.
	Model() string

	// Dim is the length of every vector.
	Dim() int
}

// Result is what Embed returns.
type Result struct {
	Vectors [][]float32

	// Truncated holds the positions in the input of texts that were over the
	// model's input limit and had their tail cut off.
	Truncated []int
}
