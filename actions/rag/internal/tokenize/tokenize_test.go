package tokenize

import (
	"reflect"
	"testing"
)

func TestTokenize(t *testing.T) {
	cases := []struct {
		text string
		want []string
	}{
		{"Section 5. The Department", []string{"section", "5", "the", "department"}},
		{"HB0002", []string{"hb0002"}},
		{"", nil},
		{"   ", nil},
		{"co-owner's rights", []string{"co", "owner", "s", "rights"}},
	}
	for _, c := range cases {
		got := Tokenize(c.text)
		if !reflect.DeepEqual(got, c.want) {
			t.Errorf("Tokenize(%q) = %v, want %v", c.text, got, c.want)
		}
	}
}

// TestTokenize_RentDoesNotMatchTrenton is the regression case PR #122
// itself documented: substring matching on "rent" incorrectly returned
// "APPOINT-Trenton TABER". Tokenizing on word boundaries must never
// produce the same term for both.
func TestTokenize_RentDoesNotMatchTrenton(t *testing.T) {
	rentTerms := Tokenize("rent")
	trentonTerms := Tokenize("APPOINT-Trenton TABER")

	for _, rt := range rentTerms {
		for _, tt := range trentonTerms {
			if rt == tt {
				t.Fatalf("Tokenize produced a shared term %q between %q and %q — this is exactly the false positive PR #122 fixed", rt, "rent", "APPOINT-Trenton TABER")
			}
		}
	}
}
