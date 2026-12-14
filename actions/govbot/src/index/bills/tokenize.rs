//! The one rule for turning text into search terms, used both to build the BM25 index and to
//! read a query, so the two sides can never disagree.

/// Lowercase terms split on every character that isn't an ASCII letter or digit.
///
/// Whole terms, never substrings: the old metadata search matched "rent" inside
/// "APPOINT-Trenton TABER" (PR #122); here that is `appoint`, `trenton`, `taber`, none of
/// which equals `rent`.
///
/// Only ASCII letters and digits count: an accented letter splits a word ("café" gives `caf`).
/// Changing that changes every index's terms, so bump `bm25::FORMAT` with it.
pub fn tokenize(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_lowercases() {
        let cases: [(&str, &[&str]); 7] = [
            ("Section 5. The Department", &["section", "5", "the", "department"]),
            ("HB0002", &["hb0002"]),
            ("", &[]),
            ("   ", &[]),
            ("co-owner's rights", &["co", "owner", "s", "rights"]),
            // Only ASCII letters are word characters.
            ("café über", &["caf", "ber"]),
            ("§16-13-101.", &["16", "13", "101"]),
        ];
        for (text, want) in cases {
            assert_eq!(tokenize(text), want, "{text:?}");
        }
    }

    #[test]
    fn rent_does_not_match_trenton() {
        let rent = tokenize("rent");
        let trenton = tokenize("APPOINT-Trenton TABER");
        assert!(rent.iter().all(|r| !trenton.contains(r)), "{trenton:?}");
    }
}
