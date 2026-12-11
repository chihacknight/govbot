package main

import (
	"context"
	"fmt"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
)

// ranker is what search_legislation needs: ask a question, get back ranked
// results in search.Response. Satisfied by *hybrid.Searcher when vectors were
// loaded, or by bm25Only otherwise — chosen once at startup in load(), not
// re-decided per call.
type ranker interface {
	Query(ctx context.Context, text string, limit int) (search.Response, error)
}

// bm25Only adapts search.Query (a plain function, not a type with methods) to
// ranker, for when no vector file was given at startup. BM25 cannot fail —
// there is no network call, no model — so it always returns a nil error.
type bm25Only struct{ idx *index.Index }

func (b bm25Only) Query(_ context.Context, text string, limit int) (search.Response, error) {
	return search.Query(b.idx, text, limit), nil
}

const (
	defaultSearchLimit = 10
	maxSearchLimit     = 50

	// jurisdictionOverfetch and maxSearchDepth: --jurisdiction filtering is
	// not built into search/hybrid/dense itself (a real gap, tracked — see
	// the Phase 6 plan's "Risks" list). Filtering here, after a deeper
	// unfiltered ranking, is an approximation: it can miss a relevant result
	// that ranked below maxSearchDepth in the unfiltered list. Said plainly
	// in the response's own Caveats, not hidden.
	jurisdictionOverfetch = 5
	maxSearchDepth        = 500
)

// SearchInput is search_legislation's input.
type SearchInput struct {
	Query string `json:"query" jsonschema:"the question or topic to search for, in plain language"`
	// Jurisdiction, Session, and BillID below all use omitempty/non-pointer
	// zero values to mean "unset" — simpler for a model to produce correctly
	// than an explicit null, and these fields have no meaningful empty value
	// of their own (an empty jurisdiction code or bill id is never real data).
	Jurisdiction string `json:"jurisdiction,omitempty" jsonschema:"restrict results to one jurisdiction's locale code (e.g. ca, il, usa, wy); omit to search every cloned jurisdiction"`
	Limit        int    `json:"limit,omitempty" jsonschema:"maximum results to return (default 10, max 50)"`
}

// GetBillInput is get_bill's input: the three keys search_legislation's own
// results carry, so a caller who already has a result in hand can ask for
// that exact bill's full text without re-ranking anything.
type GetBillInput struct {
	Jurisdiction string `json:"jurisdiction" jsonschema:"locale code, exactly as returned by search_legislation (e.g. ca, il, usa, wy)"`
	Session      string `json:"session" jsonschema:"legislative session, exactly as returned by search_legislation (e.g. '104th', '20252026', '119')"`
	BillID       string `json:"bill_id" jsonschema:"bill identifier, exactly as returned by search_legislation (e.g. 'HB0002', 'SB105')"`
}

// registerTools adds search_legislation and get_bill to server. idx backs
// get_bill's exact lookup directly; r backs search_legislation's ranking —
// two different jobs over the same index, kept as two tools rather than one
// with a "mode" flag, because an exact match found a real id/jurisdiction
// collision problem (see search.LookupBill's doc comment) that ranking alone
// cannot be trusted to solve.
func registerTools(server *mcp.Server, idx *index.Index, r ranker) {
	mcp.AddTool(server, &mcp.Tool{
		Name: "search_legislation",
		Description: "Search cloned legislative bill text by topic or question, in plain language " +
			"(exact phrasing is not required). Returns ranked passages, each citing a repository, " +
			"commit, and file path, so every result can be checked against the actual source text.",
	}, searchHandler(r))

	mcp.AddTool(server, &mcp.Tool{
		Name: "get_bill",
		Description: "Look up one specific bill by its exact jurisdiction, session, and identifier " +
			"(as returned by search_legislation), returning all of its indexed text in document order. " +
			"Use this instead of search_legislation once you already know exactly which bill you want.",
	}, getBillHandler(idx))
}

func searchHandler(r ranker) mcp.ToolHandlerFor[SearchInput, search.Response] {
	return func(ctx context.Context, _ *mcp.CallToolRequest, in SearchInput) (*mcp.CallToolResult, search.Response, error) {
		if strings.TrimSpace(in.Query) == "" {
			return nil, search.Response{}, fmt.Errorf("query must not be empty")
		}
		limit := in.Limit
		if limit <= 0 {
			limit = defaultSearchLimit
		} else if limit > maxSearchLimit {
			limit = maxSearchLimit
		}

		depth := limit
		if in.Jurisdiction != "" {
			depth = limit * jurisdictionOverfetch
			if depth > maxSearchDepth {
				depth = maxSearchDepth
			}
		}

		resp, err := r.Query(ctx, in.Query, depth)
		if err != nil {
			// A plain Go error here becomes a *tool* error (CallToolResult.IsError),
			// not a protocol error: the model sees why ("Ollama is down" etc.) and
			// can decide what to do next, rather than the call just vanishing.
			return nil, search.Response{}, fmt.Errorf("search_legislation: %w", err)
		}
		if in.Jurisdiction != "" {
			resp = filterByJurisdiction(resp, in.Jurisdiction, limit)
		} else if len(resp.Results) > limit {
			resp.Results = resp.Results[:limit]
			resp.Truncation.Returned = limit
		}
		return textResult(summarize(resp)), resp, nil
	}
}

func getBillHandler(idx *index.Index) mcp.ToolHandlerFor[GetBillInput, search.Response] {
	return func(_ context.Context, _ *mcp.CallToolRequest, in GetBillInput) (*mcp.CallToolResult, search.Response, error) {
		for name, v := range map[string]string{"jurisdiction": in.Jurisdiction, "session": in.Session, "bill_id": in.BillID} {
			if strings.TrimSpace(v) == "" {
				return nil, search.Response{}, fmt.Errorf("get_bill: %s must not be empty", name)
			}
		}
		resp, ok := search.LookupBill(idx, in.Jurisdiction, in.Session, in.BillID)
		if !ok {
			return nil, search.Response{}, fmt.Errorf("get_bill: no bill found for jurisdiction=%q session=%q bill_id=%q "+
				"(these must match a search_legislation result's own fields exactly)", in.Jurisdiction, in.Session, in.BillID)
		}
		return textResult(summarize(resp)), resp, nil
	}
}

// filterByJurisdiction keeps only resp's results from jurisdiction, up to
// limit, and makes the approximation explicit in Caveats (see
// jurisdictionOverfetch's doc comment above) rather than letting the
// Truncation numbers imply more confidence than the filtering actually has.
func filterByJurisdiction(resp search.Response, jurisdiction string, limit int) search.Response {
	checked := len(resp.Results) // how deep the unfiltered ranking went, before filtering
	var kept []search.Result
	matching := 0
	for _, r := range resp.Results {
		if r.Jurisdiction != jurisdiction {
			continue
		}
		matching++
		if len(kept) < limit {
			kept = append(kept, r)
		}
	}
	resp.Results = kept
	resp.Truncation = search.Truncation{Returned: len(kept), TotalMatching: matching, Limit: limit}
	resp.Caveats = append(resp.Caveats, fmt.Sprintf(
		"Filtered to jurisdiction %q from the top %d unfiltered results; a relevant result ranked "+
			"below that cutoff would not appear here.", jurisdiction, checked))
	return resp
}

// summarize renders resp as text for the model to read directly, alongside
// the structured Response the SDK also sends (see textResult).
func summarize(resp search.Response) string {
	var b strings.Builder
	fmt.Fprintf(&b, "%d result(s) of %d checked (mode: %s).\n", resp.Truncation.Returned, resp.Truncation.TotalMatching, resp.Query.Mode)
	for _, c := range resp.Caveats {
		fmt.Fprintf(&b, "Note: %s\n", c)
	}
	if len(resp.Results) == 0 {
		b.WriteString("No results.\n")
		return b.String()
	}
	for i, r := range resp.Results {
		section := r.Section
		if section == "" {
			section = "(no section)"
		}
		fmt.Fprintf(&b, "\n%d. [%s/%s] %s — %s\n   %s\n   source: %s @ %s — %s\n",
			i+1, r.Jurisdiction, r.BillID, r.Title, section, r.Snippet, r.Repository, shortCommit(r.Commit), r.Path)
	}
	return b.String()
}

func shortCommit(c string) string {
	if len(c) > 12 {
		return c[:12]
	}
	return c
}

func textResult(text string) *mcp.CallToolResult {
	return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: text}}}
}
