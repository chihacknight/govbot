package corpus

import (
	"encoding/json"
	"os"
	"regexp"
)

// billMetadata is the subset of an OCD bill's metadata.json this package
// reads. The full schema (schemas/metadata.schema.json in this monorepo)
// carries far more — sponsorships, actions, citations — but the RAG
// pipeline's job is routing bill text to a citation, not re-modeling the
// bill.
type billMetadata struct {
	Identifier         string `json:"identifier"`
	Title              string `json:"title"`
	LegislativeSession string `json:"legislative_session"`
	// Subject is the jurisdiction's own topic tags. Only some scrapers fill
	// it: verified California does, Illinois and USA leave it empty. The
	// eval harness uses it as a free answer key (see internal/eval).
	Subject      []string `json:"subject"`
	Jurisdiction struct {
		ID   string `json:"id"`
		Name string `json:"name"`
	} `json:"jurisdiction"`
}

func readBillMetadata(path string) (billMetadata, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return billMetadata{}, err
	}
	var m billMetadata
	if err := json.Unmarshal(raw, &m); err != nil {
		return billMetadata{}, err
	}
	return m, nil
}

var stateSegment = regexp.MustCompile(`\bstate:([a-z]{2,3})\b`)

// localeFromJurisdictionID derives the short locale code ("il", "usa")
// govbot's own CLI and MCP server use, from an OCD jurisdiction id.
//
// Federal is the one place the two vocabularies disagree — verified on
// real data: Illinois is "ocd-jurisdiction/country:us/state:il/government"
// but Congress is "ocd-jurisdiction/country:us/government", with no
// state: segment at all. The PR this pipeline extends hit the same
// asymmetry in query/ocd.rs; this mirrors that rule so citations use the
// same locale codes the rest of govbot does.
func localeFromJurisdictionID(id string) string {
	if m := stateSegment.FindStringSubmatch(id); m != nil {
		return m[1]
	}
	return "usa"
}
