// Package corpus discovers bills in a cloned govbot_data directory and
// resolves, for each one, the single authoritative text to index.
//
// A bill on disk is not one file. A cloned repo like
//
//	country:us/state:il/sessions/104th/bills/HB3262/
//	  metadata.json
//	  files/
//	    bill_content_Introduced_extracted.txt
//	    bill_content_House_Amendment_001_extracted.txt
//
// carries every version the jurisdiction ever published for that bill,
// mixed with amendments, in whatever naming convention that jurisdiction's
// scraper happens to use. This package turns that into one addressable
// Bill with a ranked list of Versions, so later stages don't each have to
// rediscover "which file is the real bill text".
package corpus

// Version is one piece of text published for a bill: an introduced draft,
// an engrossed or enrolled version, or an amendment.
type Version struct {
	// Note is the jurisdiction's own label for this version, taken from
	// metadata.json's versions[].note — e.g. "Introduced", "Enrolled",
	// "Engrossed in House", "House Amendment 001". This is the only
	// reliable signal for what a version is: filenames vary by
	// jurisdiction (WY prefixes with the bill id; IL uses a fixed
	// "bill_content_" stem; Congress uses its own bill-slug scheme) and
	// none of them agree, but every jurisdiction's extracted text carries
	// this exact note in its own header (see clean.go), so classification
	// keys off Note, never the filename.
	Note string

	// IsAmendment is true when Note names an amendment rather than a
	// version of the bill's own text (see classifyNote). Amendments are
	// discovered, always, but excluded from the default authoritative
	// pick — see Bill.Authoritative.
	IsAmendment bool

	// Rank orders non-amendment versions by how authoritative they are:
	// lower is more authoritative. See versionRank.
	Rank int

	// TextPath is the absolute path to this version's *_extracted.txt
	// file. Empty if this version has no extracted text (e.g. the PDF
	// failed extraction, or only a media type extraction doesn't yet
	// support was published).
	TextPath string
}

// Bill is one piece of legislation, with every version discovered for it.
type Bill struct {
	// Identifier is the bill's own id, e.g. "HB3262", "SB575", "HR8303".
	Identifier string

	// Title, LegislativeSession, Jurisdiction come straight from
	// metadata.json, carried through to every citation so a result never
	// needs a second lookup to be shown to a person.
	Title              string
	LegislativeSession string
	Jurisdiction       string // locale code: "il", "usa", "wy", ...

	// Subjects are the jurisdiction's own topic tags from metadata.json;
	// empty for jurisdictions whose scraper doesn't populate them (IL, USA).
	Subjects []string

	// MetadataPath is the absolute path to this bill's metadata.json,
	// which doubles as the bill's directory anchor for building citation
	// paths relative to the repo root.
	MetadataPath string

	// RepoRoot is the absolute path to the cloned repo's root (the git
	// working tree), used to compute citation-relative paths and to read
	// the repo's current commit.
	RepoRoot string

	// Versions holds every version discovered for this bill, in the order
	// found on disk. Use Authoritative and Amendments to select from it.
	Versions []Version
}

// Authoritative returns the version that should represent this bill by
// default: the highest-ranked non-amendment version that actually has
// extracted text. Returns false if no such version exists (e.g. every
// version is an amendment, or none extracted successfully).
//
// Ranking, not "the newest version" or "the first file found", because
// bill directories don't record a reliable chronological order across
// jurisdictions, but every jurisdiction's version notes fall into the same
// handful of lifecycle stages (see versionRank).
func (b Bill) Authoritative() (Version, bool) {
	best := -1
	for i, v := range b.Versions {
		if v.IsAmendment || v.TextPath == "" {
			continue
		}
		if best == -1 || v.Rank < b.Versions[best].Rank {
			best = i
		}
	}
	if best == -1 {
		return Version{}, false
	}
	return b.Versions[best], true
}

// Amendments returns every amendment version with extracted text, for
// callers that opt into indexing them (--include-amendments).
func (b Bill) Amendments() []Version {
	var out []Version
	for _, v := range b.Versions {
		if v.IsAmendment && v.TextPath != "" {
			out = append(out, v)
		}
	}
	return out
}
