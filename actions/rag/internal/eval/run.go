package eval

import (
	"context"
	"fmt"
	"math"
	"sort"

	"github.com/chihacknight/govbot/actions/rag/internal/dense"
	"github.com/chihacknight/govbot/actions/rag/internal/hybrid"
	"github.com/chihacknight/govbot/actions/rag/internal/index"
	"github.com/chihacknight/govbot/actions/rag/internal/search"
)

// Searcher returns chunk-level results for a query, best first. It is a
// function type so Run can score any ranker — BM25, dense, hybrid, or a fake in
// tests — without knowing how it works.
//
// It can fail, and that must stay visible. A dense searcher depends on a running
// embedding server; if that quietly returned "no results" when the server died
// mid-run, the eval would report a recall of zero, which reads as a finding about
// the method instead of a broken setup.
type Searcher func(queryText string) ([]search.Result, error)

// DefaultChunkDepth is how many chunks a Searcher is asked for. It has to be
// well above k: results are chunks, so one bill can fill many top slots. It also
// has to leave room for scoping: a scoped query drops other jurisdictions'
// results afterwards, and California is only about a quarter of the corpus, so
// 5,000 chunks still leave over a thousand of them to fill ten bill slots.
const DefaultChunkDepth = 5000

// BM25Searcher adapts search.Query over idx to a Searcher.
func BM25Searcher(idx *index.Index, chunkDepth int) Searcher {
	return func(queryText string) ([]search.Result, error) {
		return search.Query(idx, queryText, chunkDepth).Results, nil
	}
}

// DenseSearcher adapts a dense.Searcher to a Searcher. depth is how many
// documents to ask for; as with BM25, it should be well above k, because results
// are documents and several of one bill's can fill the top slots.
func DenseSearcher(s *dense.Searcher, depth int) Searcher {
	return func(queryText string) ([]search.Result, error) {
		resp, err := s.Query(context.Background(), queryText, depth)
		return resp.Results, err
	}
}

// HybridSearcher adapts a hybrid.Searcher to a Searcher. depth is how many
// documents to ask for, as with the other searchers.
func HybridSearcher(s *hybrid.Searcher, depth int) Searcher {
	return func(queryText string) ([]search.Result, error) {
		resp, err := s.Query(context.Background(), queryText, depth)
		return resp.Results, err
	}
}

// QueryResult is how one query did.
type QueryResult struct {
	ID       string  `json:"id"`
	Category string  `json:"category"`
	Text     string  `json:"text"`
	Recall   float64 `json:"recall"`
	RR       float64 `json:"reciprocal_rank"`
	NDCG     float64 `json:"ndcg"`
	// TopScore is the score of the best chunk returned by whichever ranker ran:
	// the BM25 score, or for a dense ranker the cosine similarity (0 if nothing
	// came back, and always 0 for identifier lookups, which compute no score). For
	// offtopic queries this is the number a "nothing relevant" cutoff is chosen
	// from. Scores from different rankers are not comparable with each other.
	TopScore float64 `json:"top_score"`
	// Retrieved is the top-k bill keys, so a snapshot diff shows *what*
	// changed, not only that a number moved.
	Retrieved []string `json:"retrieved"`
}

// Aggregate is the mean over a group of queries. Metric fields are zero for
// the offtopic group, which has no relevant bills to measure against.
type Aggregate struct {
	Queries      int     `json:"queries"`
	Recall       float64 `json:"recall"`
	MRR          float64 `json:"mrr"`
	NDCG         float64 `json:"ndcg"`
	TopScoreMean float64 `json:"top_score_mean"`
	TopScoreMin  float64 `json:"top_score_min"`
	TopScoreMax  float64 `json:"top_score_max"`
}

// Report is the full result of one eval run. Overall excludes offtopic
// queries; they appear only under ByCategory.
type Report struct {
	K          int                  `json:"k"`
	Overall    Aggregate            `json:"overall"`
	ByCategory map[string]Aggregate `json:"by_category"`
	PerQuery   []QueryResult        `json:"per_query"`
}

// Run scores search against every gold query.
//
// For each query: call search, collapse the chunk results to a ranked list
// of distinct bills (each bill at the position of its best chunk), keep the
// top k, then compute recall@k, reciprocal rank, and nDCG@k against the
// query's relevant set. Metrics are averaged overall and per category.
func Run(gold []Query, searcher Searcher, k int) (Report, error) {
	rep := Report{K: k, ByCategory: map[string]Aggregate{}}

	type acc struct {
		Aggregate
		scoreSum float64
	}
	perCat := map[string]*acc{}
	overall := &acc{}

	add := func(a *acc, qr QueryResult) {
		if a.Queries == 0 {
			a.TopScoreMin = math.Inf(1)
		}
		a.Queries++
		a.Recall += qr.Recall
		a.MRR += qr.RR
		a.NDCG += qr.NDCG
		a.scoreSum += qr.TopScore
		a.TopScoreMin = math.Min(a.TopScoreMin, qr.TopScore)
		a.TopScoreMax = math.Max(a.TopScoreMax, qr.TopScore)
	}

	for _, q := range gold {
		results, err := searcher(q.Text)
		if err != nil {
			return Report{}, fmt.Errorf("query %s (%q): %w", q.ID, q.Text, err)
		}
		if q.Jurisdiction != "" {
			results = inJurisdiction(results, q.Jurisdiction)
		}
		ranked := CollapseToBills(results)
		if len(ranked) > k {
			ranked = ranked[:k]
		}

		qr := QueryResult{
			ID:        q.ID,
			Category:  q.Category,
			Text:      q.Text,
			Retrieved: ranked,
		}
		if len(results) > 0 {
			qr.TopScore = results[0].Scores.BM25
			if d := results[0].Scores.Dense; d != nil {
				qr.TopScore = *d // a dense ranker has no BM25 score; its cosine is the number that matters
			}
		}
		if q.Category != CategoryOffTopic {
			rel := q.RelevantSet()
			qr.Recall = RecallAtK(ranked, rel, k)
			qr.RR = ReciprocalRank(ranked, rel)
			qr.NDCG = NDCGAtK(ranked, rel, k)
			add(overall, qr)
		}
		if perCat[q.Category] == nil {
			perCat[q.Category] = &acc{}
		}
		add(perCat[q.Category], qr)
		rep.PerQuery = append(rep.PerQuery, qr)
	}

	finish := func(a *acc) Aggregate {
		out := a.Aggregate
		if out.Queries == 0 {
			return Aggregate{}
		}
		n := float64(out.Queries)
		out.Recall /= n
		out.MRR /= n
		out.NDCG /= n
		out.TopScoreMean = a.scoreSum / n
		return out
	}
	rep.Overall = finish(overall)
	for cat, a := range perCat {
		agg := finish(a)
		if cat == CategoryOffTopic {
			// No relevant bills exist, so the metric fields would be
			// meaningless zeros; keep only the score statistics.
			agg.Recall, agg.MRR, agg.NDCG = 0, 0, 0
		}
		rep.ByCategory[cat] = agg
	}

	rep.round()
	return rep, nil
}

// inJurisdiction keeps only the results from one jurisdiction, in order.
func inJurisdiction(results []search.Result, jurisdiction string) []search.Result {
	kept := make([]search.Result, 0, len(results))
	for _, r := range results {
		if r.Jurisdiction == jurisdiction {
			kept = append(kept, r)
		}
	}
	return kept
}

// CollapseToBills turns chunk-level results into a ranked list of distinct
// bill keys. Each bill appears once, at the rank of its best (first) chunk;
// later chunks of the same bill are dropped so they can't crowd out other
// bills, and so a metric never counts one relevant bill twice.
func CollapseToBills(results []search.Result) []string {
	seen := make(map[string]bool, len(results))
	var ranked []string
	for _, r := range results {
		key := BillKey(r.Jurisdiction, r.Session, r.BillID)
		if seen[key] {
			continue
		}
		seen[key] = true
		ranked = append(ranked, key)
	}
	return ranked
}

// round trims every float to 4 decimals so a committed snapshot is stable
// across machines (floating-point sums can differ in the last bits) and its
// diffs show real changes, not noise.
func (r *Report) round() {
	r4 := func(x float64) float64 { return math.Round(x*1e4) / 1e4 }
	roundAgg := func(a Aggregate) Aggregate {
		a.Recall, a.MRR, a.NDCG = r4(a.Recall), r4(a.MRR), r4(a.NDCG)
		a.TopScoreMean, a.TopScoreMin, a.TopScoreMax = r4(a.TopScoreMean), r4(a.TopScoreMin), r4(a.TopScoreMax)
		return a
	}
	r.Overall = roundAgg(r.Overall)
	for cat, a := range r.ByCategory {
		r.ByCategory[cat] = roundAgg(a)
	}
	for i := range r.PerQuery {
		q := &r.PerQuery[i]
		q.Recall, q.RR, q.NDCG, q.TopScore = r4(q.Recall), r4(q.RR), r4(q.NDCG), r4(q.TopScore)
	}
}

// Categories returns the categories present in the report in a fixed
// order, for stable printing.
func (r Report) Categories() []string {
	cats := make([]string, 0, len(r.ByCategory))
	for c := range r.ByCategory {
		cats = append(cats, c)
	}
	sort.Strings(cats)
	return cats
}
