package dense

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/chihacknight/govbot/actions/rag/internal/embed"
	"github.com/chihacknight/govbot/actions/rag/internal/vector"
)

// searcherFor builds vectors for testIndex() with the fake embedder and returns
// a Searcher over them.
func searcherFor(t *testing.T, limit int) (*Searcher, *hooked) {
	t.Helper()
	idx, out, emb := testIndex(), path(t), newEmb()
	if _, err := Build(context.Background(), idx, emb, BuildOptions{OutPath: out, Limit: limit}); err != nil {
		t.Fatal(err)
	}
	store, err := vector.Load(out)
	if err != nil {
		t.Fatal(err)
	}
	s, err := NewSearcher(idx, store, emb)
	if err != nil {
		t.Fatal(err)
	}
	return s, emb
}

func TestQuery_FindsTheDocumentWhoseTextItIs(t *testing.T) {
	s, _ := searcherFor(t, 0)
	target := 6
	resp, err := s.Query(context.Background(), s.idx.Docs[target].EmbedText(), 5)
	if err != nil {
		t.Fatal(err)
	}
	if resp.Query.Mode != "dense" || len(resp.Results) != 5 {
		t.Fatalf("mode %q, %d results", resp.Query.Mode, len(resp.Results))
	}
	first := resp.Results[0]
	if first.BillID != s.idx.Docs[target].BillID || first.Scores.Dense == nil || *first.Scores.Dense < 0.999 {
		t.Errorf("first result %+v, want doc %d with cosine ~1", first, target)
	}
	if first.Scores.BM25 != 0 || first.Scores.RRF != nil {
		t.Error("a dense result must carry only its dense score")
	}
	for i := 1; i < len(resp.Results); i++ {
		if *resp.Results[i].Scores.Dense > *resp.Results[i-1].Scores.Dense {
			t.Errorf("results not best-first at %d", i)
		}
	}
	if resp.Truncation.Limit != 5 || resp.Truncation.Returned != 5 {
		t.Errorf("truncation = %+v", resp.Truncation)
	}
}

func TestQuery_SharedWordsRankHigher(t *testing.T) {
	s, _ := searcherFor(t, 0)
	// Every doc body ends "number <letter>"; asking for "number g" must rank doc 6's
	// text (letter g) ahead of unrelated letters.
	resp, _ := s.Query(context.Background(), "body text number g", 3)
	if !strings.HasSuffix(s.idx.Docs[6].Body, "number g") || resp.Results[0].BillID != s.idx.Docs[6].BillID {
		t.Errorf("first result %q, want the doc whose body mentions 'number g'", resp.Results[0].BillID)
	}
}

func TestQuery_DefaultLimitAndEmptyQuery(t *testing.T) {
	s, _ := searcherFor(t, 0)
	if resp, _ := s.Query(context.Background(), "body text", 0); len(resp.Results) != 10 { // only 10 docs exist
		t.Errorf("limit 0 returned %d, want everything up to the default limit", len(resp.Results))
	}
	if _, err := s.Query(context.Background(), "   ", 5); err == nil {
		t.Error("an empty query must be an error")
	}
}

func TestQuery_EmbedderFailureIsReturnedNotSwallowed(t *testing.T) {
	s, emb := searcherFor(t, 0)
	emb.onEmbed = func([]string) error { return errors.New("ollama is down") }
	_, err := s.Query(context.Background(), "anything", 5)
	if err == nil || !strings.Contains(err.Error(), "ollama is down") {
		t.Fatalf("err = %v, want the embedder's failure", err)
	}
}

func TestQuery_IncompleteAndTruncatedStoresSayTheyAre(t *testing.T) {
	s, _ := searcherFor(t, 4) // only 4 of 10 documents embedded
	resp, _ := s.Query(context.Background(), "body text", 5)
	joined := strings.Join(resp.Caveats, " ")
	if !strings.Contains(joined, "Only 4 of 10") {
		t.Errorf("caveats = %q, want a note that coverage is 4 of 10", joined)
	}
	if len(resp.Results) != 4 {
		t.Errorf("returned %d, want only the 4 embedded documents", len(resp.Results))
	}
}

func TestNewSearcher_RefusesAMismatch(t *testing.T) {
	idx, out, emb := testIndex(), path(t), newEmb()
	if _, err := Build(context.Background(), idx, emb, BuildOptions{OutPath: out}); err != nil {
		t.Fatal(err)
	}
	store, _ := vector.Load(out)

	other := newEmb()
	other.model = "another-model"
	if _, err := NewSearcher(idx, store, other); !errors.Is(err, vector.ErrMismatch) || !strings.Contains(err.Error(), "another-model") {
		t.Errorf("different model: err = %v", err)
	}

	if _, err := NewSearcher(idx, store, &hooked{Fake: embed.NewFake(64)}); !errors.Is(err, vector.ErrMismatch) {
		t.Errorf("different dimension: err = %v", err)
	}

	changed := testIndex()
	changed.Docs[2].Body = "a rebuilt index"
	if _, err := NewSearcher(changed, store, emb); !errors.Is(err, vector.ErrMismatch) || !strings.Contains(err.Error(), "run 'embed' again") {
		t.Errorf("different index: err = %v, want a refusal that says how to fix it", err)
	}
}
