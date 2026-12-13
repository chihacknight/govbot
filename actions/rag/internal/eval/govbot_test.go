package eval

import "testing"

func TestParseGovbotPassages(t *testing.T) {
	out := []byte(`{"results":[
	  {"state":"wy","session":"2026","id":"HB0002","title":"Fast Track Permits Act.","kind":"passage",
	   "section":"§16-13-101","text":"...","scores":{"bm25":null},
	   "citation":{"repo":"wy-legislation","commit":"af8554b","path":"country:us/state:wy/x.txt"}},
	  {"state":"il","session":"104th","id":"HB2","title":"T","kind":"identity","section":"","text":"HB2 · T",
	   "scores":{"bm25":3.5},"citation":{"repo":"il-legislation","path":"p"}}]}`)
	got, err := parseGovbotPassages(out)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 {
		t.Fatalf("got %d results", len(got))
	}
	if got[0].BillID != "HB0002" || got[0].Jurisdiction != "wy" || got[0].Scores.BM25 != 0 || got[0].Kind != "passage" {
		t.Errorf("first result: %+v", got[0])
	}
	if got[1].Scores.BM25 != 3.5 || got[1].Kind != "identity" {
		t.Errorf("second result: %+v", got[1])
	}
	if keys := CollapseToBills(got); keys[0] != "wy/2026/HB0002" || keys[1] != "il/104th/HB2" {
		t.Errorf("bill keys: %v", keys)
	}
}
