package vector

import (
	"errors"
	"math"
	"math/rand"
	"os"
	"path/filepath"
	"sort"
	"testing"
)

// build writes rows through the real file format and loads them back, since a
// Store is only ever made by reading a file.
func build(t *testing.T, m Manifest, ids []int32, vecs [][]float32) *Store {
	t.Helper()
	path := filepath.Join(t.TempDir(), "v.bin")
	w, err := Create(path, m)
	if err != nil {
		t.Fatal(err)
	}
	if err := w.Append(ids, vecs, nil); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	s, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func unit(rng *rand.Rand, dim int) []float32 {
	v := make([]float32, dim)
	var sum float64
	for i := range v {
		v[i] = float32(rng.NormFloat64())
		sum += float64(v[i]) * float64(v[i])
	}
	for i := range v {
		v[i] /= float32(math.Sqrt(sum))
	}
	return v
}

// Worked out by hand in two dimensions: query (1,0) against
// A=(1,0) -> 1, C=(0.6,0.8) -> 0.6, B=(0,1) -> 0, D=(-1,0) -> -1.
func TestTopK_HandComputedCosines(t *testing.T) {
	s := build(t, Manifest{Model: "m", Dim: 2},
		[]int32{10, 11, 12, 13},
		[][]float32{{1, 0}, {0, 1}, {0.6, 0.8}, {-1, 0}})

	hits, err := s.TopK([]float32{1, 0}, 3)
	if err != nil {
		t.Fatal(err)
	}
	want := []Hit{{10, 1}, {12, 0.6}, {11, 0}}
	if len(hits) != 3 {
		t.Fatalf("got %d hits, want 3", len(hits))
	}
	for i, h := range hits {
		if h.DocID != want[i].DocID || math.Abs(float64(h.Score-want[i].Score)) > 1e-6 {
			t.Errorf("hit %d = %+v, want %+v", i, h, want[i])
		}
	}
}

// The parallel, heap-based search must return exactly what sorting every score
// would, for any worker count.
func TestTopK_MatchesFullSortForAnyWorkerCount(t *testing.T) {
	rng := rand.New(rand.NewSource(7))
	const dim, rows = 16, 500
	ids := make([]int32, rows)
	vecs := make([][]float32, rows)
	for i := range vecs {
		ids[i] = int32(1000 + i*3)
		vecs[i] = unit(rng, dim)
	}
	s := build(t, Manifest{Model: "m", Dim: dim}, ids, vecs)
	q := unit(rng, dim)

	naive := make([]Hit, rows)
	for i := range naive {
		naive[i] = Hit{DocID: int(ids[i]), Score: dot(q, vecs[i])}
	}
	sort.Slice(naive, func(i, j int) bool { return better(naive[i], naive[j]) })

	for _, workers := range []int{1, 3, 7, 64} {
		got, err := s.topK(q, 25, workers)
		if err != nil {
			t.Fatal(err)
		}
		for i := range got {
			if got[i] != naive[i] {
				t.Fatalf("workers=%d: hit %d = %+v, want %+v", workers, i, got[i], naive[i])
			}
		}
	}
}

func TestTopK_TiesGoToTheLowerDocID(t *testing.T) {
	s := build(t, Manifest{Model: "m", Dim: 2}, []int32{5, 3, 9}, [][]float32{{1, 0}, {1, 0}, {1, 0}})
	hits, _ := s.TopK([]float32{1, 0}, 3)
	if hits[0].DocID != 3 || hits[1].DocID != 5 || hits[2].DocID != 9 {
		t.Errorf("order = %v, want 3, 5, 9 so results never vary between runs", hits)
	}
}

func TestTopK_EdgeCases(t *testing.T) {
	s := build(t, Manifest{Model: "m", Dim: 2}, []int32{1, 2}, [][]float32{{1, 0}, {0, 1}})
	if hits, _ := s.TopK([]float32{1, 0}, 10); len(hits) != 2 {
		t.Errorf("k larger than the store: got %d hits, want 2", len(hits))
	}
	if hits, _ := s.TopK([]float32{1, 0}, 0); len(hits) != 0 {
		t.Errorf("k=0: got %d hits", len(hits))
	}
	if _, err := s.TopK([]float32{1, 0, 0}, 1); err == nil {
		t.Error("a query of the wrong length must be an error, not a wrong answer")
	}
}

func TestFile_RoundTripAcrossBlocksKeepsTruncated(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v.bin")
	m := Manifest{Model: "m", Dim: 2, IndexFingerprint: "abc"}
	w, err := Create(path, m)
	if err != nil {
		t.Fatal(err)
	}
	w.Append([]int32{1, 2}, [][]float32{{1, 0}, {0, 1}}, []int32{2})
	w.Append([]int32{3}, [][]float32{{0.6, 0.8}}, nil)
	w.Close()

	s, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	if s.Manifest != m || s.Len() != 3 || s.PartialTail {
		t.Fatalf("manifest %+v len %d partial %v", s.Manifest, s.Len(), s.PartialTail)
	}
	if len(s.Truncated) != 1 || s.Truncated[0] != 2 {
		t.Errorf("Truncated = %v, want [2]", s.Truncated)
	}
	if hits, _ := s.TopK([]float32{0.6, 0.8}, 1); hits[0].DocID != 3 {
		t.Errorf("best hit = %d, want 3", hits[0].DocID)
	}
}

func TestCreate_RefusesToOverwrite(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v.bin")
	if _, err := Create(path, Manifest{Model: "m", Dim: 2}); err != nil {
		t.Fatal(err)
	}
	if _, err := Create(path, Manifest{Model: "m", Dim: 2}); err == nil {
		t.Fatal("creating over an existing store must fail; an hour of embedding is not to be lost to a typo")
	}
}

func TestWriter_RejectsBadVectors(t *testing.T) {
	w, _ := Create(filepath.Join(t.TempDir(), "v.bin"), Manifest{Model: "m", Dim: 2})
	if err := w.Append([]int32{1}, [][]float32{{1, 0, 0}}, nil); err == nil {
		t.Error("wrong length must be rejected")
	}
	if err := w.Append([]int32{1}, [][]float32{{3, 4}}, nil); err == nil {
		t.Error("a non-unit vector must be rejected: cosine would silently be wrong")
	}
}

func TestOpenAppend_RefusesADifferentManifest(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v.bin")
	m := Manifest{Model: "m", Dim: 2, IndexFingerprint: "abc"}
	w, _ := Create(path, m)
	w.Append([]int32{1}, [][]float32{{1, 0}}, nil)
	w.Close()

	for name, other := range map[string]Manifest{
		"different model": {Model: "other", Dim: 2, IndexFingerprint: "abc"},
		"different dim":   {Model: "m", Dim: 3, IndexFingerprint: "abc"},
		"different index": {Model: "m", Dim: 2, IndexFingerprint: "xyz"},
	} {
		if _, _, err := OpenAppend(path, other); !errors.Is(err, ErrMismatch) {
			t.Errorf("%s: err = %v, want ErrMismatch", name, err)
		}
	}
}

// A run that dies mid-write leaves a half block. It must be noticed, dropped on
// resume, and the earlier blocks kept.
func TestResume_DropsAHalfWrittenBlock(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v.bin")
	m := Manifest{Model: "m", Dim: 2}
	w, _ := Create(path, m)
	w.Append([]int32{1, 2}, [][]float32{{1, 0}, {0, 1}}, nil)
	w.Append([]int32{3, 4}, [][]float32{{1, 0}, {0, 1}}, nil)
	w.Close()

	// Cut the file part-way through the second block.
	info, _ := os.Stat(path)
	if err := os.Truncate(path, info.Size()-9); err != nil {
		t.Fatal(err)
	}

	s, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	if s.Len() != 2 || !s.PartialTail {
		t.Fatalf("Len=%d PartialTail=%v, want 2 rows and a flagged partial tail", s.Len(), s.PartialTail)
	}

	w2, existing, err := OpenAppend(path, m)
	if err != nil {
		t.Fatal(err)
	}
	if existing.Len() != 2 {
		t.Fatalf("resume sees %d rows, want the 2 safely on disk", existing.Len())
	}
	w2.Append([]int32{3, 4}, [][]float32{{1, 0}, {0, 1}}, nil)
	w2.Close()

	final, _ := Load(path)
	if final.Len() != 4 || final.PartialTail {
		t.Errorf("after resuming: Len=%d PartialTail=%v, want 4 and clean", final.Len(), final.PartialTail)
	}
}

func TestLoad_CorruptBlockIsDetected(t *testing.T) {
	path := filepath.Join(t.TempDir(), "v.bin")
	w, _ := Create(path, Manifest{Model: "m", Dim: 2})
	w.Append([]int32{1}, [][]float32{{1, 0}}, nil)
	w.Append([]int32{2}, [][]float32{{0, 1}}, nil)
	w.Close()

	raw, _ := os.ReadFile(path)
	raw[len(raw)-6] ^= 0xFF // flip a bit inside the second block's vector data
	os.WriteFile(path, raw, 0o644)

	s, err := Load(path)
	if err != nil {
		t.Fatal(err)
	}
	if s.Len() != 1 || !s.PartialTail {
		t.Errorf("Len=%d PartialTail=%v: a block failing its checksum must be dropped and flagged", s.Len(), s.PartialTail)
	}
}

func TestLoad_RejectsNonStoreFiles(t *testing.T) {
	path := filepath.Join(t.TempDir(), "x.bin")
	os.WriteFile(path, []byte("this is not a vector store at all"), 0o644)
	if _, err := Load(path); err == nil {
		t.Fatal("expected a bad-header error")
	}
}

// BenchmarkTopK_Million measures a search over about the size the real corpus
// will be: 1,040,000 vectors of 384 numbers (1.6 GB).
//
//	go test ./internal/vector -run XXX -bench Million -benchtime 5x
func BenchmarkTopK_Million(b *testing.B) {
	const dim, rows = 384, 1_040_000
	rng := rand.New(rand.NewSource(1))
	s := &Store{Manifest: Manifest{Model: "m", Dim: dim}, DocIDs: make([]int32, rows), vecs: make([]float32, rows*dim)}
	for i := range s.DocIDs {
		s.DocIDs[i] = int32(i)
	}
	for i := range s.vecs {
		s.vecs[i] = float32(rng.NormFloat64()) * 0.05
	}
	q := unit(rng, dim)
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		if _, err := s.TopK(q, 500); err != nil {
			b.Fatal(err)
		}
	}
}
