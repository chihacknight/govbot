package corpus

import "testing"

func TestIsAmendmentNote(t *testing.T) {
	cases := []struct {
		note string
		want bool
	}{
		{"Introduced", false},
		{"Enrolled", false},
		{"Engrossed in House", false},
		{"House Amendment 001", true},  // real IL note, HB3262
		{"Senate Amendment 1", true},
		{"amendment", true},
		{"", false},
	}
	for _, c := range cases {
		if got := isAmendmentNote(c.note); got != c.want {
			t.Errorf("isAmendmentNote(%q) = %v, want %v", c.note, got, c.want)
		}
	}
}

func TestVersionRank_PrefersEnrolledOverIntroduced(t *testing.T) {
	enrolled := versionRank("Enrolled")
	engrossed := versionRank("Engrossed in House")
	introduced := versionRank("Introduced")
	unknown := versionRank("Some Weird Future Note")

	if !(enrolled < engrossed && engrossed < introduced && introduced < unknown) {
		t.Fatalf("expected enrolled < engrossed < introduced < unknown, got %d %d %d %d",
			enrolled, engrossed, introduced, unknown)
	}
}

func TestVersionRank_CaseInsensitive(t *testing.T) {
	if versionRank("ENROLLED") != versionRank("enrolled") {
		t.Fatal("versionRank should be case-insensitive")
	}
}
