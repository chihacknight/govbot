package eval

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os/exec"
	"strings"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
)

// GovbotSearcher runs the Rust port, `govbot query passages`, once per query, so its
// rankings are scored by exactly the same rules as the Go searchers. bin is the govbot
// binary; govbotDir the folder holding repos/ and the index/ that `govbot index bills`
// wrote; jurisdictions are searched together, in this order (it breaks score ties, as
// document order does in the Go index).
func GovbotSearcher(bin, govbotDir string, jurisdictions []string, depth int) Searcher {
	return func(queryText string) ([]search.Result, error) {
		cmd := exec.Command(bin, "query", "passages", "--govbot-dir", govbotDir,
			"--jurisdiction", strings.Join(jurisdictions, ","),
			"--text", queryText, "--limit", fmt.Sprint(depth))
		var stderr bytes.Buffer
		cmd.Stderr = &stderr
		out, err := cmd.Output()
		if err != nil {
			return nil, fmt.Errorf("govbot query passages: %v: %s", err, strings.TrimSpace(stderr.String()))
		}
		return parseGovbotPassages(out)
	}
}

// govbotPassages is the part of `govbot query passages`' answer the eval reads
// (schemas/govbot.query.passages.schema.json has all of it).
type govbotPassages struct {
	Results []struct {
		State   string `json:"state"`
		Session string `json:"session"`
		ID      string `json:"id"`
		Title   string `json:"title"`
		Kind    string `json:"kind"`
		Section string `json:"section"`
		Text    string `json:"text"`
		Scores  struct {
			BM25 *float64 `json:"bm25"`
		} `json:"scores"`
		Citation struct {
			Repo   string `json:"repo"`
			Commit string `json:"commit"`
			Path   string `json:"path"`
		} `json:"citation"`
	} `json:"results"`
}

func parseGovbotPassages(out []byte) ([]search.Result, error) {
	var resp govbotPassages
	if err := json.Unmarshal(out, &resp); err != nil {
		return nil, fmt.Errorf("reading govbot's answer: %w", err)
	}
	results := make([]search.Result, 0, len(resp.Results))
	for _, r := range resp.Results {
		var bm25 float64
		if r.Scores.BM25 != nil {
			bm25 = *r.Scores.BM25
		}
		results = append(results, search.Result{
			BillID:       r.ID,
			Jurisdiction: r.State,
			Session:      r.Session,
			Title:        r.Title,
			Section:      r.Section,
			Snippet:      r.Text,
			Scores:       search.Scores{BM25: bm25},
			Repository:   r.Citation.Repo,
			Commit:       r.Citation.Commit,
			Path:         r.Citation.Path,
			Kind:         index.Kind(r.Kind),
		})
	}
	return results, nil
}
