package search

import "github.com/chihacknight/govbot/actions/rag/internal/index"

// LookupBill returns every chunk of the one bill named by all three keys
// together, in document order, or false if no document matches.
//
// This is deliberately not IdentifierMatch: that matches on bill id alone, and
// an id is not unique across jurisdictions (measured: 1,447 ids are shared,
// e.g. California's SB105 and Illinois's SB105 are different bills). "Get this
// specific bill" needs jurisdiction and session too, so a caller who already
// knows which bill they mean never gets back the wrong one.
func LookupBill(idx *index.Index, jurisdiction, session, billID string) (Response, bool) {
	var docs []index.Doc
	for _, doc := range idx.Docs {
		if doc.Kind == index.KindIdentity {
			continue // see matchByIdentifier's doc comment: the marker, not the content
		}
		if doc.Jurisdiction == jurisdiction && doc.Session == session && doc.BillID == billID {
			docs = append(docs, doc)
		}
	}
	if len(docs) == 0 {
		return Response{}, false
	}

	results := make([]Result, 0, len(docs))
	for _, doc := range docs {
		results = append(results, Result{
			BillID:       doc.BillID,
			Jurisdiction: doc.Jurisdiction,
			Session:      doc.Session,
			Title:        doc.Title,
			Section:      doc.Section,
			Snippet:      truncateSnippet(doc.Body, snippetMaxRunes),
			Scores:       Scores{}, // no ranking was done; this is an exact lookup, like matchByIdentifier
			Repository:   doc.Repository,
			Commit:       doc.Commit,
			Path:         doc.Path,
			Kind:         doc.Kind,
		})
	}
	return Response{
		Query:      QueryEcho{Text: jurisdiction + "/" + session + "/" + billID, Mode: "lookup"},
		Results:    results,
		Truncation: Truncation{Returned: len(results), TotalMatching: len(results), Limit: 0},
		Caveats:    []string{"Matched by exact jurisdiction, session, and bill identifier, not free-text relevance."},
	}, true
}
