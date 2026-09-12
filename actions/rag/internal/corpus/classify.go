package corpus

import "strings"

// isAmendmentNote reports whether a version's note names an amendment
// rather than a version of the bill's own text.
//
// Verified on real data: IL's HB3262 carries versions named "Introduced"
// and "House Amendment 001" side by side in the same versions[] array —
// there is no separate schema field marking one an amendment. Wyoming
// instead signals it in the filename ("..._Amendment_..._Failed.pdf"), but
// its extracted-text header still carries the same note text through
// Source: versions - <note>, so keying off Note (not the filename) is the
// one rule that works for both.
func isAmendmentNote(note string) bool {
	return strings.Contains(strings.ToLower(note), "amendment")
}

// versionRank orders non-amendment version notes from most authoritative
// (0) to least. Unrecognized notes rank last but are never dropped — an
// unfamiliar note from a jurisdiction we haven't seen yet is still a real
// version of the bill, just not preferred over a known-later stage.
//
// The ordering follows the bill lifecycle common across OCD jurisdictions:
// a bill is introduced, may be amended and re-engrossed by one chamber,
// then enrolled once both chambers agree. "Enrolled" is the closest thing
// to authoritative text this data has; govbot has no legislator roster and
// no independent signal for "this became law", so Enrolled is the ceiling.
func versionRank(note string) int {
	n := strings.ToLower(note)
	switch {
	case strings.Contains(n, "enrolled"):
		return 0
	case strings.Contains(n, "engrossed"):
		return 1
	case strings.Contains(n, "substitute"):
		return 2
	case strings.Contains(n, "introduced"):
		return 3
	case n == "":
		return 1000 // no note at all: keep, but never prefer over a named stage
	default:
		return 999
	}
}
