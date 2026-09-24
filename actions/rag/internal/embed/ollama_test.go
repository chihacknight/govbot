package embed

import (
	"context"
	"encoding/json"
	"fmt"
	"math"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"
)

// fakeOllama imitates the parts of Ollama's /api/embed this package relies on,
// as observed against the real server: an array of inputs, a "too long"
// refusal (HTTP 400) when truncate is false and a text is over the limit, and
// an unnormalized vector per text. A text's "tokens" here are its words.
type fakeOllama struct {
	maxWords  int // 0 = no limit
	failFirst int // answer the first N requests with HTTP 500
	noModel   bool

	mu       sync.Mutex
	requests []recordedRequest
	served   int
}

type recordedRequest struct {
	Inputs   []string
	Truncate bool
}

func (f *fakeOllama) server(t *testing.T) *httptest.Server {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var req embedRequest
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), 400)
			return
		}
		f.mu.Lock()
		f.requests = append(f.requests, recordedRequest{req.Input, req.Truncate})
		f.served++
		n := f.served
		f.mu.Unlock()

		w.Header().Set("Content-Type", "application/json")
		if n <= f.failFirst {
			w.WriteHeader(500)
			json.NewEncoder(w).Encode(map[string]string{"error": "boom"})
			return
		}
		if f.noModel {
			w.WriteHeader(404)
			json.NewEncoder(w).Encode(map[string]string{"error": fmt.Sprintf("model %q not found, try pulling it first", req.Model)})
			return
		}
		out := make([][]float32, len(req.Input))
		for i, text := range req.Input {
			words := len(strings.Fields(text))
			if f.maxWords > 0 && words > f.maxWords && !req.Truncate {
				w.WriteHeader(400)
				json.NewEncoder(w).Encode(map[string]string{"error": "the input length exceeds the context length"})
				return
			}
			if f.maxWords > 0 && words > f.maxWords {
				words = f.maxWords
			}
			out[i] = []float32{float32(words) * 3, 4, 0} // deliberately not unit length
		}
		json.NewEncoder(w).Encode(map[string]any{"embeddings": out})
	}))
	t.Cleanup(srv.Close)
	return srv
}

func (f *fakeOllama) log() []recordedRequest {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]recordedRequest(nil), f.requests...)
}

func newTestEmbedder(t *testing.T, f *fakeOllama, batch int) *Ollama {
	t.Helper()
	srv := f.server(t)
	o, err := NewOllama(context.Background(), OllamaOptions{BaseURL: srv.URL, BatchSize: batch, RetryDelay: time.Millisecond})
	if err != nil {
		t.Fatal(err)
	}
	return o
}

func norm(v []float32) float64 {
	var s float64
	for _, x := range v {
		s += float64(x) * float64(x)
	}
	return math.Sqrt(s)
}

func TestOllama_LearnsDimAndNormalizes(t *testing.T) {
	o := newTestEmbedder(t, &fakeOllama{}, 8)
	if o.Dim() != 3 || o.Model() != "all-minilm" {
		t.Fatalf("Dim=%d Model=%q, want 3 and all-minilm", o.Dim(), o.Model())
	}
	res, err := o.Embed(context.Background(), []string{"one two", "one two three four"})
	if err != nil {
		t.Fatal(err)
	}
	for i, v := range res.Vectors {
		if math.Abs(norm(v)-1) > 1e-6 {
			t.Errorf("vector %d has length %v, want 1 (the server returned unnormalized vectors)", i, norm(v))
		}
	}
	// Worked out by hand: {6,4,0} / sqrt(52) = {0.83205, 0.55470, 0}.
	if math.Abs(float64(res.Vectors[0][0])-0.83205) > 1e-4 {
		t.Errorf("first component = %v, want 0.83205", res.Vectors[0][0])
	}
}

func TestOllama_BatchesAndKeepsOrder(t *testing.T) {
	f := &fakeOllama{}
	o := newTestEmbedder(t, f, 4)
	texts := make([]string, 10)
	for i := range texts {
		texts[i] = strings.Repeat("w ", i+1) // i+1 words: distinguishes each text
	}
	before := len(f.log())
	res, err := o.Embed(context.Background(), texts)
	if err != nil {
		t.Fatal(err)
	}
	if got := len(f.log()) - before; got != 3 {
		t.Errorf("10 texts at batch 4 made %d requests, want 3", got)
	}
	for i, v := range res.Vectors {
		want := float64(3*(i+1)) / math.Sqrt(float64(9*(i+1)*(i+1)+16))
		if math.Abs(float64(v[0])-want) > 1e-5 {
			t.Errorf("vector %d out of order: first component %v, want %v", i, v[0], want)
		}
	}
	if len(res.Truncated) != 0 {
		t.Errorf("Truncated = %v, want none", res.Truncated)
	}
}

// The behavior found on real chunks: 25% were over the limit. One bad text in
// a batch must not fail the batch, must not be silently cut, and must not make
// the good texts get cut.
func TestOllama_OverlongTextIsIsolatedAndReported(t *testing.T) {
	f := &fakeOllama{maxWords: 5}
	o := newTestEmbedder(t, f, 8)
	texts := []string{"a b", "c d e", "long one two three four five six seven", "f g", "h i j"}
	before := len(f.log())

	res, err := o.Embed(context.Background(), texts)
	if err != nil {
		t.Fatal(err)
	}
	if len(res.Truncated) != 1 || res.Truncated[0] != 2 {
		t.Fatalf("Truncated = %v, want [2]", res.Truncated)
	}
	truncatedRequests := 0
	for _, r := range f.log()[before:] {
		if r.Truncate {
			truncatedRequests++
			if len(r.Inputs) != 1 || r.Inputs[0] != texts[2] {
				t.Errorf("a truncating request carried %v, want only the overlong text", r.Inputs)
			}
		}
	}
	if truncatedRequests != 1 {
		t.Errorf("%d requests allowed truncation, want exactly 1", truncatedRequests)
	}
	// The overlong text was cut to 5 words, so its vector matches a 5-word text's.
	want := float64(15) / math.Sqrt(15*15+16)
	if math.Abs(float64(res.Vectors[2][0])-want) > 1e-5 {
		t.Errorf("overlong vector first component %v, want %v", res.Vectors[2][0], want)
	}
	// Its neighbors were embedded whole.
	if want := float64(6) / math.Sqrt(36+16); math.Abs(float64(res.Vectors[0][0])-want) > 1e-5 {
		t.Errorf("neighbor vector %v, want %v", res.Vectors[0][0], want)
	}
}

func TestOllama_SeveralOverlongTextsAllReported(t *testing.T) {
	o := newTestEmbedder(t, &fakeOllama{maxWords: 2}, 8)
	res, err := o.Embed(context.Background(), []string{"a b c", "d", "e f g h", "i", "j k l"})
	if err != nil {
		t.Fatal(err)
	}
	got := fmt.Sprint(res.Truncated)
	if got != "[0 2 4]" {
		t.Errorf("Truncated = %s, want [0 2 4], in input order", got)
	}
}

func TestOllama_MissingModelHintsHowToFix(t *testing.T) {
	srv := (&fakeOllama{noModel: true}).server(t)
	_, err := NewOllama(context.Background(), OllamaOptions{BaseURL: srv.URL, Model: "nope"})
	if err == nil || !strings.Contains(err.Error(), "ollama pull nope") {
		t.Fatalf("err = %v, want a hint to run: ollama pull nope", err)
	}
}

func TestOllama_UnreachableServerSaysSo(t *testing.T) {
	srv := httptest.NewServer(http.NotFoundHandler())
	url := srv.URL
	srv.Close() // now nothing is listening
	_, err := NewOllama(context.Background(), OllamaOptions{BaseURL: url, MaxRetries: 1, RetryDelay: time.Millisecond})
	if err == nil || !strings.Contains(err.Error(), "is it running") {
		t.Fatalf("err = %v, want a message asking whether Ollama is running", err)
	}
}

func TestOllama_RetriesServerErrorsThenSucceeds(t *testing.T) {
	f := &fakeOllama{failFirst: 2}
	srv := f.server(t)
	// The constructor's probe absorbs the two failures via retries.
	o, err := NewOllama(context.Background(), OllamaOptions{BaseURL: srv.URL, RetryDelay: time.Millisecond})
	if err != nil {
		t.Fatalf("expected retries to ride out two 500s, got %v", err)
	}
	if o.Dim() != 3 {
		t.Errorf("Dim = %d", o.Dim())
	}
	if n := len(f.log()); n != 3 {
		t.Errorf("made %d requests, want 3 (two failures then success)", n)
	}
}

func TestOllama_GivesUpAfterRetries(t *testing.T) {
	srv := (&fakeOllama{failFirst: 100}).server(t)
	_, err := NewOllama(context.Background(), OllamaOptions{BaseURL: srv.URL, MaxRetries: 2, RetryDelay: time.Millisecond})
	if err == nil || !strings.Contains(err.Error(), "after 2 retries") {
		t.Fatalf("err = %v, want a give-up message naming the retry count", err)
	}
}

func TestOllama_EmptyTextIsRejected(t *testing.T) {
	o := newTestEmbedder(t, &fakeOllama{}, 8)
	if _, err := o.Embed(context.Background(), []string{"ok", "   "}); err == nil || !strings.Contains(err.Error(), "text 1 is empty") {
		t.Fatalf("err = %v, want an error naming text 1", err)
	}
}

func TestOllama_CancelledContextStops(t *testing.T) {
	o := newTestEmbedder(t, &fakeOllama{}, 8)
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	if _, err := o.Embed(ctx, []string{"a"}); err == nil {
		t.Fatal("expected an error from a cancelled context")
	}
}

func TestFake_SharedWordsMeanHigherCosine(t *testing.T) {
	f := NewFake(64)
	res, err := f.Embed(context.Background(), []string{"landlord raises rent", "rent increase by landlord", "chocolate chip cookies"})
	if err != nil {
		t.Fatal(err)
	}
	dot := func(a, b []float32) float64 {
		var s float64
		for i := range a {
			s += float64(a[i]) * float64(b[i])
		}
		return s
	}
	if related, unrelated := dot(res.Vectors[0], res.Vectors[1]), dot(res.Vectors[0], res.Vectors[2]); related <= unrelated {
		t.Errorf("related cosine %v should exceed unrelated %v", related, unrelated)
	}
	if math.Abs(norm(res.Vectors[0])-1) > 1e-6 {
		t.Error("fake vectors must be unit length")
	}
	again, _ := f.Embed(context.Background(), []string{"landlord raises rent"})
	if fmt.Sprint(again.Vectors[0]) != fmt.Sprint(res.Vectors[0]) {
		t.Error("fake embedder must be deterministic")
	}
}

// Live check against a real Ollama. Skipped unless asked for:
//
//	GOVBOT_RAG_LIVE_OLLAMA=1 go test ./internal/embed -run Live -v
func TestOllama_Live(t *testing.T) {
	if os.Getenv("GOVBOT_RAG_LIVE_OLLAMA") == "" {
		t.Skip("set GOVBOT_RAG_LIVE_OLLAMA=1 to run against a real Ollama with all-minilm pulled")
	}
	o, err := NewOllama(context.Background(), OllamaOptions{})
	if err != nil {
		t.Fatal(err)
	}
	long := strings.Repeat("section 12 of the act 3 ", 80) // well past 256 tokens
	res, err := o.Embed(context.Background(), []string{"rent increase", "landlord raises rent", "chocolate chip cookies", long})
	if err != nil {
		t.Fatal(err)
	}
	if o.Dim() != 384 {
		t.Errorf("Dim = %d, want 384", o.Dim())
	}
	dot := func(a, b []float32) float64 {
		var s float64
		for i := range a {
			s += float64(a[i]) * float64(b[i])
		}
		return s
	}
	related, unrelated := dot(res.Vectors[0], res.Vectors[1]), dot(res.Vectors[0], res.Vectors[2])
	t.Logf("cos(rent increase, landlord raises rent)=%.3f  cos(rent increase, cookies)=%.3f  truncated=%v", related, unrelated, res.Truncated)
	if related < 0.5 || unrelated > 0.3 {
		t.Errorf("meaning check failed: related %.3f (want > 0.5), unrelated %.3f (want < 0.3)", related, unrelated)
	}
	if len(res.Truncated) != 1 || res.Truncated[0] != 3 {
		t.Errorf("Truncated = %v, want [3] (only the overlong text)", res.Truncated)
	}
}
