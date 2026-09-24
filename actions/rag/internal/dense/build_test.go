package dense

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// testIndex has 10 documents: two identity docs and eight passages.
func testIndex() *index.Index {
	idx := index.New()
	for i := 0; i < 10; i++ {
		d := index.Doc{Kind: index.KindPassage, BillID: "HB" + string(rune('A'+i)), Title: "Title", Jurisdiction: "il", Session: "104th", Section: "Section 1", Body: "body text number " + string(rune('a'+i))}
		if i%5 == 0 {
			d.Kind = index.KindIdentity
			d.Body = d.BillID + " · Title · IL 104th"
		}
		idx.AddDoc(d, nil)
	}
	idx.Finalize()
	return idx
}

func path(t *testing.T) string { return filepath.Join(t.TempDir(), "v.bin") }

// hooked wraps an embedder so a test can watch or interfere with it.
type hooked struct {
	*embed.Fake
	model    string
	onEmbed  func(texts []string) error // called first; a returned error aborts
	truncate func(text string) bool     // which texts to report as cut
}

func (h *hooked) Model() string {
	if h.model != "" {
		return h.model
	}
	return h.Fake.Model()
}

func (h *hooked) Embed(ctx context.Context, texts []string) (embed.Result, error) {
	if h.onEmbed != nil {
		if err := h.onEmbed(texts); err != nil {
			return embed.Result{}, err
		}
	}
	res, err := h.Fake.Embed(ctx, texts)
	if err == nil && h.truncate != nil {
		for i, t := range texts {
			if h.truncate(t) {
				res.Truncated = append(res.Truncated, i)
			}
		}
	}
	return res, err
}

func newEmb() *hooked { return &hooked{Fake: embed.NewFake(512)} }

func seen(t *testing.T, s *vector.Store) map[int32]int {
	t.Helper()
	m := map[int32]int{}
	for _, id := range s.DocIDs {
		m[id]++
	}
	return m
}

func TestBuild_EmbedsEveryDocumentOnceFromItsEmbedText(t *testing.T) {
	idx, out := testIndex(), path(t)
	var calls []Progress
	rep, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, BlockSize: 3, Progress: func(p Progress) { calls = append(calls, p) }})
	if err != nil {
		t.Fatal(err)
	}
	if rep.Total != 10 || rep.Embedded != 10 || rep.AlreadyDone != 0 {
		t.Errorf("report = %+v", rep)
	}
	if len(calls) != 4 || calls[3].Done != 10 || calls[0].Done != 3 {
		t.Errorf("progress after each of 4 blocks should be 3,6,9,10; got %+v", calls)
	}

	s, err := vector.Load(out)
	if err != nil {
		t.Fatal(err)
	}
	if s.Len() != 10 || s.IndexFingerprint != idx.Fingerprint() || s.Model != "fake" || s.Dim != 512 {
		t.Fatalf("store: len %d manifest %+v", s.Len(), s.Manifest)
	}
	for id, n := range seen(t, s) {
		if n != 1 {
			t.Errorf("doc %d stored %d times", id, n)
		}
	}
	// Searching with a document's own embed text must find that document first
	// with cosine 1: this proves each vector was made from EmbedText, in place.
	for i := range idx.Docs {
		q, _ := embed.NewFake(512).Embed(context.Background(), []string{idx.Docs[i].EmbedText()})
		hits, _ := s.TopK(q.Vectors[0], 1)
		if hits[0].DocID != i || hits[0].Score < 0.9999 {
			t.Errorf("doc %d: best hit %+v, want itself with score ~1", i, hits[0])
		}
	}
}

func TestBuild_RefusesToOverwriteWithoutResume(t *testing.T) {
	out := path(t)
	if _, err := Build(context.Background(), testIndex(), newEmb(), BuildOptions{OutPath: out}); err != nil {
		t.Fatal(err)
	}
	_, err := Build(context.Background(), testIndex(), newEmb(), BuildOptions{OutPath: out})
	if err == nil || !strings.Contains(err.Error(), "--resume") {
		t.Fatalf("err = %v, want a refusal that mentions --resume", err)
	}
}

func TestBuild_LimitThenResumeFinishesWithoutDuplicates(t *testing.T) {
	idx, out := testIndex(), path(t)
	rep1, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Limit: 4, BlockSize: 3})
	if err != nil || rep1.Embedded != 4 {
		t.Fatalf("first run: %+v %v", rep1, err)
	}
	rep2, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Resume: true, BlockSize: 3})
	if err != nil {
		t.Fatal(err)
	}
	if rep2.AlreadyDone != 4 || rep2.Embedded != 6 {
		t.Errorf("resume report = %+v, want 4 already done and 6 new", rep2)
	}
	s, _ := vector.Load(out)
	if s.Len() != 10 {
		t.Fatalf("Len = %d, want 10", s.Len())
	}
	for id, n := range seen(t, s) {
		if n != 1 {
			t.Errorf("doc %d stored %d times after resume", id, n)
		}
	}
	// Nothing left to do: a further resume embeds zero documents.
	rep3, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Resume: true})
	if err != nil || rep3.Embedded != 0 {
		t.Errorf("third run: %+v %v, want nothing to embed", rep3, err)
	}
}

func TestBuild_ResumeRefusedForADifferentIndexOrModel(t *testing.T) {
	idx, out := testIndex(), path(t)
	if _, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Limit: 3}); err != nil {
		t.Fatal(err)
	}

	changed := testIndex()
	changed.Docs[4].Body = "a rebuilt index with different text"
	if _, err := Build(context.Background(), changed, newEmb(), BuildOptions{OutPath: out, Resume: true}); err == nil || !strings.Contains(err.Error(), "cannot resume") {
		t.Errorf("different index: err = %v, want a refusal", err)
	}

	other := newEmb()
	other.model = "some-other-model"
	if _, err := Build(context.Background(), idx, other, BuildOptions{OutPath: out, Resume: true}); err == nil || !strings.Contains(err.Error(), "cannot resume") {
		t.Errorf("different model: err = %v, want a refusal", err)
	}

	// The refusals must not have damaged the store.
	if s, err := vector.Load(out); err != nil || s.Len() != 3 {
		t.Errorf("store after refusals: %v len %d, want intact with 3", err, s.Len())
	}
}

func TestBuild_TruncatedDocumentsAreRecordedByDocIDAndCountedAcrossRuns(t *testing.T) {
	idx, out := testIndex(), path(t)
	emb := newEmb()
	emb.truncate = func(text string) bool {
		return strings.Contains(text, "number c") || strings.Contains(text, "number h")
	}

	rep1, err := Build(context.Background(), idx, emb, BuildOptions{OutPath: out, Limit: 5, BlockSize: 2})
	if err != nil {
		t.Fatal(err)
	}
	if rep1.Truncated != 1 { // docs 0-4 include c (doc 2) but not h (doc 7)
		t.Errorf("first run truncated = %d, want 1", rep1.Truncated)
	}
	rep2, err := Build(context.Background(), idx, emb, BuildOptions{OutPath: out, Resume: true, BlockSize: 2})
	if err != nil {
		t.Fatal(err)
	}
	if rep2.Truncated != 2 {
		t.Errorf("after resume truncated = %d, want 2 across the whole store", rep2.Truncated)
	}
	s, _ := vector.Load(out)
	if len(s.Truncated) != 2 || s.Truncated[0] != 2 || s.Truncated[1] != 7 {
		t.Errorf("stored truncated docs = %v, want [2 7]", s.Truncated)
	}
}

func TestBuild_CancelledRunKeepsSavedBlocksAndResumes(t *testing.T) {
	idx, out := testIndex(), path(t)
	ctx, cancel := context.WithCancel(context.Background())
	calls := 0
	emb := newEmb()
	emb.onEmbed = func([]string) error {
		calls++
		if calls == 3 { // let two blocks (of 3) save, then stop
			cancel()
			return ctx.Err()
		}
		return nil
	}
	rep, err := Build(ctx, idx, emb, BuildOptions{OutPath: out, BlockSize: 3})
	if err == nil {
		t.Fatal("expected the cancelled run to report an error")
	}
	if rep.Embedded != 6 {
		t.Errorf("embedded before stopping = %d, want 6 (two saved blocks)", rep.Embedded)
	}
	if s, lerr := vector.Load(out); lerr != nil || s.Len() != 6 {
		t.Fatalf("store after cancel: %v len %d, want the 6 saved rows", lerr, s.Len())
	}

	rep2, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Resume: true, BlockSize: 3})
	if err != nil || rep2.AlreadyDone != 6 || rep2.Embedded != 4 {
		t.Fatalf("resume: %+v %v, want 6 already done and 4 new", rep2, err)
	}
}

// A crash mid-write leaves half a block. End to end: resume must drop it and
// re-embed those documents, not lose or duplicate them.
func TestBuild_ResumeRecoversFromAHalfWrittenBlock(t *testing.T) {
	idx, out := testIndex(), path(t)
	if _, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Limit: 6, BlockSize: 3}); err != nil {
		t.Fatal(err)
	}
	info, _ := os.Stat(out)
	if err := os.Truncate(out, info.Size()-11); err != nil {
		t.Fatal(err)
	}
	if _, err := Build(context.Background(), idx, newEmb(), BuildOptions{OutPath: out, Resume: true, BlockSize: 3}); err != nil {
		t.Fatal(err)
	}
	s, _ := vector.Load(out)
	if s.Len() != 10 || s.PartialTail {
		t.Fatalf("Len=%d PartialTail=%v, want 10 and clean", s.Len(), s.PartialTail)
	}
	for id, n := range seen(t, s) {
		if n != 1 {
			t.Errorf("doc %d stored %d times", id, n)
		}
	}
}
