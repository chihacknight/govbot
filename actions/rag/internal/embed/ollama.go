package embed

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net/http"
	"strings"
	"time"
)

// Ollama embeds text with a model served by a local Ollama daemon over HTTP.
// Ollama runs the model on the machine's GPU, which is why it is the first
// backend: measured on an M4 Max it does about 340 chunks per second.
type Ollama struct {
	opts OllamaOptions
	dim  int
}

// OllamaOptions configures an Ollama embedder. Zero values mean defaults.
type OllamaOptions struct {
	BaseURL    string        // default http://localhost:11434
	Model      string        // default "all-minilm"
	BatchSize  int           // texts per request, default 64 (measured fastest of 8/32/64/128 was 64-128)
	Client     *http.Client  // default: 5 minute timeout per request
	MaxRetries int           // retries for network errors and 5xx, default 3
	RetryDelay time.Duration // first retry delay, doubled each time, default 250ms
}

// errTooLong marks Ollama's "input exceeds the context length" refusal.
var errTooLong = errors.New("input exceeds the model's context length")

// NewOllama connects to Ollama and learns the model's vector length by
// embedding one short text. That makes a wrong setup fail here, with a clear
// message, instead of an hour into building an index.
func NewOllama(ctx context.Context, opts OllamaOptions) (*Ollama, error) {
	if opts.BaseURL == "" {
		opts.BaseURL = "http://localhost:11434"
	}
	if opts.Model == "" {
		opts.Model = "all-minilm"
	}
	if opts.BatchSize <= 0 {
		opts.BatchSize = 64
	}
	if opts.Client == nil {
		opts.Client = &http.Client{Timeout: 5 * time.Minute}
	}
	if opts.MaxRetries <= 0 {
		opts.MaxRetries = 3
	}
	if opts.RetryDelay <= 0 {
		opts.RetryDelay = 250 * time.Millisecond
	}
	o := &Ollama{opts: opts}

	vecs, err := o.embedBatch(ctx, []string{"dimension probe"}, true)
	if err != nil {
		return nil, err
	}
	o.dim = len(vecs[0])
	return o, nil
}

func (o *Ollama) Model() string { return o.opts.Model }
func (o *Ollama) Dim() int      { return o.dim }

// Embed splits texts into batches. If Ollama refuses a batch as too long, the
// batch is halved until the offending text is alone; only that one is retried
// with truncation allowed, and it is recorded. With about 1% of real chunks
// over the limit, this costs a few extra requests, not a slow path.
func (o *Ollama) Embed(ctx context.Context, texts []string) (Result, error) {
	for i, t := range texts {
		if strings.TrimSpace(t) == "" {
			return Result{}, fmt.Errorf("embed: text %d is empty", i)
		}
	}
	res := Result{Vectors: make([][]float32, len(texts))}
	for start := 0; start < len(texts); start += o.opts.BatchSize {
		end := start + o.opts.BatchSize
		if end > len(texts) {
			end = len(texts)
		}
		if err := o.fill(ctx, texts, start, end, &res); err != nil {
			return Result{}, err
		}
	}
	return res, nil
}

// fill embeds texts[start:end] into res, splitting on a too-long refusal.
func (o *Ollama) fill(ctx context.Context, texts []string, start, end int, res *Result) error {
	vecs, err := o.embedBatch(ctx, texts[start:end], false)
	if err == nil {
		copy(res.Vectors[start:end], vecs)
		return nil
	}
	if !errors.Is(err, errTooLong) {
		return err
	}
	if end-start == 1 {
		vecs, err := o.embedBatch(ctx, texts[start:end], true)
		if err != nil {
			return err
		}
		res.Vectors[start] = vecs[0]
		res.Truncated = append(res.Truncated, start)
		return nil
	}
	mid := start + (end-start)/2
	if err := o.fill(ctx, texts, start, mid, res); err != nil {
		return err
	}
	return o.fill(ctx, texts, mid, end, res)
}

type embedRequest struct {
	Model     string   `json:"model"`
	Input     []string `json:"input"`
	Truncate  bool     `json:"truncate"`
	KeepAlive string   `json:"keep_alive"`
}

type embedResponse struct {
	Embeddings [][]float32 `json:"embeddings"`
	Error      string      `json:"error"`
}

// embedBatch makes one request, retrying network errors and 5xx. It checks
// the answer's shape and normalizes each vector.
func (o *Ollama) embedBatch(ctx context.Context, texts []string, truncate bool) ([][]float32, error) {
	body, err := json.Marshal(embedRequest{Model: o.opts.Model, Input: texts, Truncate: truncate, KeepAlive: "30m"})
	if err != nil {
		return nil, err
	}

	var lastErr error
	delay := o.opts.RetryDelay
	for attempt := 0; attempt <= o.opts.MaxRetries; attempt++ {
		if attempt > 0 {
			select {
			case <-ctx.Done():
				return nil, ctx.Err()
			case <-time.After(delay):
			}
			delay *= 2
		}
		vecs, retry, err := o.post(ctx, body, len(texts))
		if err == nil {
			return vecs, nil
		}
		if !retry {
			return nil, err
		}
		lastErr = err
	}
	return nil, fmt.Errorf("ollama unavailable after %d retries: %w", o.opts.MaxRetries, lastErr)
}

// post sends one request. retry reports whether the failure is worth retrying.
func (o *Ollama) post(ctx context.Context, body []byte, want int) (vecs [][]float32, retry bool, err error) {
	req, err := http.NewRequestWithContext(ctx, http.MethodPost, o.opts.BaseURL+"/api/embed", bytes.NewReader(body))
	if err != nil {
		return nil, false, err
	}
	req.Header.Set("Content-Type", "application/json")

	resp, err := o.opts.Client.Do(req)
	if err != nil {
		if ctx.Err() != nil {
			return nil, false, ctx.Err()
		}
		return nil, true, fmt.Errorf("cannot reach Ollama at %s (is it running?): %w", o.opts.BaseURL, err)
	}
	defer resp.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(resp.Body, 256<<20))
	if err != nil {
		return nil, true, fmt.Errorf("reading Ollama's answer: %w", err)
	}

	var out embedResponse
	jsonErr := json.Unmarshal(raw, &out)

	if resp.StatusCode >= 500 {
		return nil, true, fmt.Errorf("ollama returned %s: %s", resp.Status, truncateForError(out.Error, raw))
	}
	if resp.StatusCode != http.StatusOK || out.Error != "" {
		msg := truncateForError(out.Error, raw)
		lower := strings.ToLower(msg)
		switch {
		case strings.Contains(lower, "exceeds the context length"):
			return nil, false, errTooLong
		case strings.Contains(lower, "not found"):
			return nil, false, fmt.Errorf("ollama has no model %q (%s); try: ollama pull %s", o.opts.Model, msg, o.opts.Model)
		}
		return nil, false, fmt.Errorf("ollama returned %s: %s", resp.Status, msg)
	}
	if jsonErr != nil {
		return nil, false, fmt.Errorf("ollama's answer was not JSON: %w", jsonErr)
	}

	if len(out.Embeddings) != want {
		return nil, false, fmt.Errorf("asked for %d vectors, ollama returned %d", want, len(out.Embeddings))
	}
	for i, v := range out.Embeddings {
		if o.dim != 0 && len(v) != o.dim {
			return nil, false, fmt.Errorf("vector %d has length %d, expected %d", i, len(v), o.dim)
		}
		if err := normalize(v); err != nil {
			return nil, false, fmt.Errorf("vector %d: %w", i, err)
		}
	}
	return out.Embeddings, false, nil
}

// normalize scales v to length 1 in place. Ollama's vectors were measured to
// be normalized already, but its docs don't promise it, and the cosine
// shortcut (dot product) is only right for unit vectors.
func normalize(v []float32) error {
	var sum float64
	for _, x := range v {
		sum += float64(x) * float64(x)
	}
	if sum == 0 || math.IsNaN(sum) || math.IsInf(sum, 0) {
		return errors.New("vector has no usable length (all zeros or not a number)")
	}
	scale := float32(1 / math.Sqrt(sum))
	for i := range v {
		v[i] *= scale
	}
	return nil
}

func truncateForError(msg string, raw []byte) string {
	if msg == "" {
		msg = string(raw)
	}
	if len(msg) > 200 {
		msg = msg[:200] + "..."
	}
	return strings.TrimSpace(msg)
}
