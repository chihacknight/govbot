//! Splits a bill's cleaned text into overlapping passages small enough for the embedding
//! model, each prefixed with enough identity to make sense when retrieved alone.
//!
//! The Wyoming HB0002 passages are checked exactly in `tests/bill_text_chunk.rs` (a deliberate
//! change rewrites its goldens with `UPDATE_GOLDENS=1` and bumps [`CHUNKER_VERSION`], as does
//! any change to cleaning).

use std::sync::LazyLock;

use regex::Regex;

/// The per-bill facts put in front of every passage before it is embedded: a retriever returns
/// passages, not bills, so each one has to say what it is from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub bill_id: String,
    pub title: String,
    /// Locale code, e.g. "wy".
    pub jurisdiction: String,
    pub session: String,
}

impl Identity {
    /// "HB0002 · Fast Track Permits Act · WY 2026 · §16-13-101", leaving out empty parts. Also
    /// the text of a bill's identity document, so "what identifies a bill" has one definition.
    pub fn header(&self, section: &str) -> String {
        let mut parts: Vec<String> = Vec::with_capacity(4);
        if !self.bill_id.is_empty() {
            parts.push(self.bill_id.clone());
        }
        if !self.title.is_empty() {
            parts.push(self.title.clone());
        }
        let mut loc = self.jurisdiction.to_uppercase();
        if !self.session.is_empty() {
            loc = format!("{loc} {}", self.session).trim().to_string();
        }
        if !loc.is_empty() {
            parts.push(loc);
        }
        if !section.is_empty() {
            parts.push(section.to_string());
        }
        parts.join(" · ")
    }
}

/// One passage of a bill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// The identity header, a blank line, then the body: what gets embedded and stored.
    pub text: String,
    /// The passage without the header: what is shown and what BM25 scores (the header's words
    /// would otherwise be repeated into every passage).
    pub body: String,
    /// The latest section or statute heading before this passage ("§16-13-101",
    /// "Section 2"); empty before the first one (the title and sponsor block).
    pub section: String,
    /// 0-based position among the bill's passages.
    pub index: usize,
    /// Words in `body`.
    pub word_count: usize,
}

/// Window size, in words. Words stand in for the model's tokens; the size was measured
/// against the real tokenizer (see [`DEFAULT_TARGET_WORDS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// 0 means [`DEFAULT_TARGET_WORDS`].
    pub target_words: usize,
    /// 0 means no overlap.
    pub overlap_words: usize,
}

/// Sized to the model, not guessed: with all-MiniLM-L6-v2 (256-token limit) on 400 real
/// passages from il, usa, wy and ca, header included, 21% of 180-word passages went over the
/// limit (legal text runs well above 1.3 tokens a word), 2.6% at 140 and 1.4% at 110. BM25 was
/// the same at 180 and 110.
pub const DEFAULT_TARGET_WORDS: usize = 110;
/// 20% of the target, so a sentence cut at a passage boundary is whole in a neighbour.
pub const DEFAULT_OVERLAP_WORDS: usize = 22;
/// Bump whenever the passages of the same repo change with the same options: [`split`] cuts
/// differently, or a bill's text is found or picked differently (`corpus`). It is part of each
/// index's key, so an index made the old way shows as outdated and is rebuilt (its vectors for
/// unchanged passages are kept). 2: the overlap never carries more than `overlap_words`.
/// 3: "Section N" is a heading only in a heading's shape, not mid-sentence. 4: text read from
/// `substance.jsonl` (two_branch repos), and more states' version names ranked.
/// 5: `substance.jsonl` paths confined to the bill's folder, its redline flag read first.
/// 6: page codes and line numbers melted into one-line text (Illinois) are removed, so is
/// ilga.gov's page title, and a site's "too large to show" notice is not a version.
pub const CHUNKER_VERSION: u32 = 6;

/// The documented defaults, overlap included.
impl Default for Options {
    fn default() -> Self {
        Options { target_words: DEFAULT_TARGET_WORDS, overlap_words: DEFAULT_OVERLAP_WORDS }
    }
}

// The three heading patterns, spelled out as ASCII (Rust's \d, \s and \b are Unicode by
// default).

/// "Section 1.", "SECTION 2.", and Illinois's "Section 805-575." (without the `-575` part the
/// label lost what identifies the provision): a capital S and the number's period, followed by
/// a space. Inside a paragraph it also has to start a sentence ([`starts_sentence`]), so a
/// cross-reference ("as defined in section 3 of the Act", "under Section 3. The") is not one.
static SECTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    // `\s` is Unicode here: California puts a non-breaking space after "SECTION 1.".
    // `$`: a heading alone on its line is a paragraph of its own ("Section 300." in Wyoming).
    Regex::new(r"(?:Section|SECTION)\s+([0-9]+(?:-[0-9]+)?[A-Za-z]?)\.(?:\s|$)").unwrap()
});

/// Whether a "Section N." starts a line, or follows the end of a sentence (Illinois runs
/// headings into one line: "...this Act. Section 5. The ..."), so it opens something new. A line
/// number left between them ("...Act. 11    Section 10.") is skipped.
fn starts_sentence(before: &str) -> bool {
    let on_line = before.trim_end_matches([' ', '\t']);
    if on_line.is_empty() || on_line.ends_with(['\n', '\r']) {
        return true; // "...TRANSFERS]\n\nSection 300." (Wyoming's budget bills)
    }
    let ends = |s: &str| s.is_empty() || s.ends_with(['\n', '\r', '.', ':', ';', ')', '"', '\u{201d}']);
    let rest = before.trim_end();
    if ends(rest) {
        return true;
    }
    let without_number = rest.trim_end_matches(|c: char| c.is_ascii_digit());
    without_number.len() < rest.len() && ends(without_number.trim_end())
}

/// A statute citation opening its own definition, "16-13-101. Permitting timeline ...".
/// The ". " after it is required, so a cross-reference mid-sentence ("as provided in
/// 16-13-101,") is not a heading.
static STATUTE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([0-9]+[A-Za-z]?-[0-9]+[A-Za-z]?-[0-9]+(?:\.[0-9]+)?[A-Za-z]?)\.[\t\n\x0c\r ]").unwrap()
});

/// Congress's "SEC. 10101. REPEAL OF ...". The next word must be all capitals: a sentence
/// after a cross-reference ("by SEC. 5. This section ...") capitalizes only its first letter.
static SEC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"SEC\.[\t\n\x0c\r ]+([0-9]+[A-Za-z]?)\.[\t\n\x0c\r ]+[A-Z]+(?-u:\b)").unwrap()
});

/// The heading a paragraph opens with, if one of the three patterns matches at its start.
fn section_label(paragraph: &str) -> Option<String> {
    let at_start = |re: &Regex| {
        re.captures(paragraph)
            .filter(|c| c.get(0).is_some_and(|m| m.start() == 0))
            .map(|c| c[1].to_string())
    };
    if let Some(n) = at_start(&SECTION_RE) {
        return Some(format!("Section {n}"));
    }
    if let Some(n) = at_start(&STATUTE_RE) {
        return Some(format!("§{n}"));
    }
    at_start(&SEC_RE).map(|n| format!("Section {n}"))
}

/// Every position after 0 where a heading starts, sorted, without duplicates.
fn heading_positions(text: &str) -> Vec<usize> {
    let sections = SECTION_RE.find_iter(text).map(|m| m.start()).filter(|&p| starts_sentence(&text[..p]));
    let mut positions: Vec<usize> = [&*STATUTE_RE, &*SEC_RE]
        .into_iter()
        .flat_map(|re| re.find_iter(text).map(|m| m.start()))
        .chain(sections)
        .filter(|&p| p > 0)
        .collect();
    positions.sort_unstable();
    positions.dedup();
    positions
}

/// Splits each paragraph at every heading inside it. Illinois and Congress text often arrives
/// as one long paragraph with "Section 5." mid-line (Illinois HB3433), unlike Wyoming's
/// page-shaped paragraphs. One scan per paragraph: rescanning the tail after each heading was
/// measured at 17x slower on the full corpus.
fn explode_headings(paragraphs: Vec<&str>) -> Vec<&str> {
    let mut out = Vec::with_capacity(paragraphs.len());
    for p in paragraphs {
        let mut start = 0;
        for pos in heading_positions(p) {
            out.push(&p[start..pos]);
            start = pos;
        }
        out.push(&p[start..]);
    }
    out
}

fn word_count(s: &str) -> usize {
    s.split_whitespace().count()
}

/// Turns cleaned text into passages.
///
/// Paragraphs (cleaned text has one per blank-line-separated block, split further at every
/// heading) are grouped into windows of up to `target_words`. A new section always starts a
/// new window with no overlap carried in, since overlap keeps one section's sentences whole,
/// it shouldn't blend two sections. Within a section, each window starts with the trailing
/// paragraphs of the one before. A paragraph bigger than a window on its own is cut into
/// overlapping word windows.
pub fn split(cleaned_text: &str, id: &Identity, opts: Options) -> Vec<Chunk> {
    let target = if opts.target_words == 0 { DEFAULT_TARGET_WORDS } else { opts.target_words };
    let overlap = opts.overlap_words;
    let pieces = explode_headings(split_paragraphs(cleaned_text));

    let mut chunks: Vec<Chunk> = Vec::new();
    let mut pending: Vec<&str> = Vec::new();
    let mut pending_words = 0usize;
    let mut current_section = String::new();

    let append = |chunks: &mut Vec<Chunk>, section: &str, body: String| {
        chunks.push(Chunk {
            text: format!("{}\n\n{body}", id.header(section)),
            word_count: word_count(&body),
            section: section.to_string(),
            index: chunks.len(),
            body,
        });
    };

    for p in pieces {
        if let Some(label) = section_label(p) {
            // A new section: close the window, carrying nothing over.
            if !pending.is_empty() {
                append(&mut chunks, &current_section, pending.join("\n\n"));
                (pending, pending_words) = (Vec::new(), 0);
            }
            current_section = label;
        }

        let words = word_count(p);
        if words > target {
            // Start clean, then window the oversized paragraph.
            if !pending.is_empty() {
                append(&mut chunks, &current_section, pending.join("\n\n"));
                (pending, pending_words) = (Vec::new(), 0);
            }
            for sub in window_words(p, target, overlap) {
                append(&mut chunks, &current_section, sub);
            }
            continue;
        }

        if pending_words > 0 && pending_words + words > target {
            // The window is full: close it and carry its tail into the next one.
            append(&mut chunks, &current_section, pending.join("\n\n"));
            (pending, pending_words) = tail_overlap(&pending, overlap);
        }
        pending.push(p);
        pending_words += words;
    }
    if !pending.is_empty() {
        append(&mut chunks, &current_section, pending.join("\n\n"));
    }
    chunks
}

fn split_paragraphs(text: &str) -> Vec<&str> {
    text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).collect()
}

/// What seeds the next window: the trailing whole paragraphs of `pending` that fit in
/// `overlap_words`, so the overlap starts at a paragraph and keeps sentences whole. When even
/// the last paragraph is longer than that, its last `overlap_words` words instead. Never more
/// than `overlap_words`: carrying a whole long paragraph made windows of up to twice the
/// target, past the embedding model's 256-token limit.
fn tail_overlap<'a>(pending: &[&'a str], overlap_words: usize) -> (Vec<&'a str>, usize) {
    if overlap_words == 0 || pending.is_empty() {
        return (Vec::new(), 0);
    }
    let (mut start, mut total) = (pending.len(), 0);
    for (i, p) in pending.iter().enumerate().rev() {
        let w = word_count(p);
        if total + w > overlap_words {
            break;
        }
        (start, total) = (i, total + w);
    }
    if start == pending.len() {
        return (vec![last_words(pending[pending.len() - 1], overlap_words)], overlap_words);
    }
    (pending[start..].to_vec(), total)
}

/// `p` from the start of its `n`-th word from the end, spacing kept as it is.
fn last_words(p: &str, n: usize) -> &str {
    let words: Vec<&str> = p.split_whitespace().collect();
    if words.len() <= n {
        return p;
    }
    // Each word is a slice of `p`, so its offset is where it starts in `p`.
    let start = words[words.len() - n].as_ptr() as usize - p.as_ptr() as usize;
    &p[start..]
}

/// Cuts one oversized paragraph into overlapping word windows.
fn window_words(p: &str, target: usize, overlap: usize) -> Vec<String> {
    let words: Vec<&str> = p.split_whitespace().collect();
    if words.len() <= target {
        return vec![p.to_string()];
    }
    // An overlap as big as the window would never advance: fall back to no overlap.
    let step = if target > overlap { target - overlap } else { target };
    let mut out = Vec::new();
    let mut start = 0;
    while start < words.len() {
        let end = (start + target).min(words.len());
        out.push(words[start..end].join(" "));
        if end == words.len() {
            break;
        }
        start += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(target_words: usize, overlap_words: usize) -> Options {
        Options { target_words, overlap_words }
    }

    #[test]
    fn section_labels() {
        let cases = [
            ("Section 1. W.S. 16-13-101 is created to read:", Some("Section 1")),
            ("Section 2. This act shall apply to...", Some("Section 2")),
            ("16-13-101. Permitting timeline for residential building permits.", Some("§16-13-101")),
            ("(a) As used in this section:", None),
            (r#"(i) "Application" means a residential building permit application"#, None),
            // A citation mid-sentence is not a new section.
            ("As required by 16-13-101, the entity shall comply.", None),
            // Illinois's one-hyphen citation keeps its suffix.
            ("Section 805-575. Rules for the program.", Some("Section 805-575")),
            ("Section 300.", Some("Section 300")),
            // A reference to a section is not one ("amended by adding Section 805-575 as follows:").
            ("Section 805-575 as follows: (20 ILCS 805/805-575 new)", None),
            ("section 3 of the Federal Water Pollution Control Act", None),
            ("SEC. 101. SHORT TITLE. This Act", Some("Section 101")),
        ];
        for (para, want) in cases {
            assert_eq!(section_label(para).as_deref(), want, "{para}");
        }
    }

    /// A cross-reference mid-paragraph never cuts it, in any case; a heading after a sentence
    /// end still does (Illinois runs headings into one line).
    #[test]
    fn a_section_reference_is_not_a_heading() {
        let congress = "SEC. 2. DEFINITIONS. The term pollutant has the meaning given in section 3 of the Federal Water Pollution Control Act, and the Administrator shall act under Section 3. The rest.";
        assert!(heading_positions(congress).is_empty(), "{:?}", heading_positions(congress));
        let illinois = "Section 1. Short title. This Act is the Example Act. 11    Section 5. The Illinois Act is amended by adding Section 805-575 as follows: text.";
        let cuts: Vec<&str> = heading_positions(illinois).iter().map(|&p| &illinois[p..p + 10]).collect();
        assert_eq!(cuts, ["Section 5."], "after a sentence and its line number");
        let wyoming = "[BUDGET BALANCERS - TRANSFERS]\n\nSection 300.\n\n(a) The state auditor";
        assert_eq!(heading_positions(wyoming), [32], "at the start of a line, whatever ends the line before");
        let california = "do enact as follows:SECTION 1.\u{a0}Chapter 26 is added. SEC. 2. Section 570.5 is added to the Code.";
        let cuts: Vec<&str> = heading_positions(california).iter().map(|&p| &california[p..p + 7]).collect();
        assert_eq!(cuts, ["SECTION"], "a non-breaking space counts; \"Section 570.5 is added\" is a reference");
    }

    #[test]
    fn identity_header() {
        let id = Identity {
            bill_id: "HB0002".into(),
            title: "Fast Track Permits Act.".into(),
            jurisdiction: "wy".into(),
            session: "2026".into(),
        };
        assert_eq!(id.header("§16-13-101"), "HB0002 · Fast Track Permits Act. · WY 2026 · §16-13-101");
        assert_eq!(id.header(""), "HB0002 · Fast Track Permits Act. · WY 2026");
    }

    #[test]
    fn never_spans_two_sections() {
        let text = [
            "Section 1. W.S. 16-13-101 is created to read:",
            "16-13-101. Permitting timeline for residential building permits.",
            "(a) As used in this section: some short filler text here.",
            "Section 2. This act shall apply to building permit applications.",
            "Section 3. This act is effective July 1, 2026.",
        ]
        .join("\n\n");
        let id = Identity { bill_id: "HB0002".into(), ..Default::default() };
        let chunks = split(&text, &id, opts(100, 10));

        let mut saw_section_2 = false;
        for c in &chunks {
            saw_section_2 |= c.body.contains("Section 2.");
            assert!(!(saw_section_2 && c.body.contains("16-13-101. Permitting")), "{}", c.body);
        }
        for want in ["Section 1", "Section 2", "Section 3"] {
            assert!(chunks.iter().any(|c| c.section == want), "no chunk labelled {want}");
        }
    }

    #[test]
    fn heading_mid_paragraph_illinois() {
        let text = "the People of the State of Illinois, represented in the General Assembly: \
            Section 5. The Department of Natural Resources shall establish a program \
            to restore habitat along the river corridor by no later than one year \
            after the effective date of this amendatory Act.";
        let id = Identity { bill_id: "HB3433".into(), ..Default::default() };
        let chunks = split(text, &id, opts(0, 0));

        let before = chunks.iter().find(|c| c.body.contains("represented in the General Assembly")).unwrap();
        assert_ne!(before.section, "Section 5");
        let s5 = chunks.iter().find(|c| c.body.starts_with("Section 5.")).unwrap();
        assert_eq!(s5.section, "Section 5");
        assert!(!s5.body.contains("represented in the General Assembly"));
    }

    #[test]
    fn heading_mid_paragraph_congress() {
        let text = "This Act may be cited as the Test Act. \
            SEC. 101. SHORT TITLE. This Act establishes new requirements for leasing \
            of Federal land as described in the following subsections of this title.";
        let id = Identity { bill_id: "HR1".into(), ..Default::default() };
        let chunks = split(text, &id, opts(0, 0));
        let c = chunks.iter().find(|c| c.body.starts_with("SEC. 101.")).unwrap();
        assert_eq!(c.section, "Section 101");
    }

    #[test]
    fn cross_reference_is_not_a_heading() {
        assert!(heading_positions("as required by SEC. 5. This requirement applies broadly to all filings.").is_empty());
    }

    #[test]
    fn finds_a_second_heading_in_one_paragraph() {
        let text = "Section 1. First provision text here. Section 2. Second provision text here.";
        let pos = heading_positions(text);
        assert!(text[pos[0]..].starts_with("Section 2."));
    }

    #[test]
    fn oversized_paragraph_is_windowed() {
        let huge = vec!["word"; 500].join(" ");
        let id = Identity { bill_id: "TEST".into(), ..Default::default() };
        let chunks = split(&huge, &id, opts(100, 20));
        assert!(chunks.len() >= 5, "{}", chunks.len());
        assert!(chunks.iter().all(|c| c.word_count <= 100));
    }

    #[test]
    fn overlap_carries_within_a_section() {
        let mut paras = vec!["Section 1. Test section."];
        paras.extend(std::iter::repeat_n("This is filler paragraph number for testing overlap behavior here today.", 20));
        let id = Identity { bill_id: "HB0001".into(), ..Default::default() };
        let chunks = split(&paras.join("\n\n"), &id, opts(60, 20));
        assert!(chunks.len() >= 2);
        for pair in chunks.windows(2) {
            if pair[0].section != pair[1].section {
                continue;
            }
            let words: Vec<&str> = pair[0].body.split_whitespace().collect();
            let tail = words[words.len().saturating_sub(5)..].join(" ");
            assert!(pair[1].body.contains(&tail), "{}", pair[1].body);
        }
    }

    #[test]
    fn overlap_never_overfills_a_window() {
        // Paragraphs longer than the overlap but within the target: carrying a whole one over
        // used to make windows of nearly twice the target.
        let para = vec!["word"; 90].join(" ");
        let text = format!("Section 1. Test.\n\n{}", [para.as_str(); 4].join("\n\n"));
        let id = Identity { bill_id: "HB0001".into(), ..Default::default() };
        let chunks = split(&text, &id, opts(110, 22));
        assert!(chunks.len() >= 3);
        for c in &chunks {
            assert!(c.word_count <= 110 + 22, "chunk {} has {} words", c.index, c.word_count);
        }
        // The overlap still carries: chunk 2 starts with chunk 1's last 22 words.
        assert!(chunks[2].body.starts_with(last_words(&chunks[1].body, 22)), "{}", chunks[2].body);
    }

    #[test]
    fn last_words_keeps_spacing_and_counts_from_the_end() {
        assert_eq!(last_words("one two  three\nfour", 2), "three\nfour");
        assert_eq!(last_words("one two", 5), "one two");
    }

    #[test]
    fn default_options_have_overlap() {
        let d = Options::default();
        assert_eq!((d.target_words, d.overlap_words), (DEFAULT_TARGET_WORDS, DEFAULT_OVERLAP_WORDS));
        assert!(d.overlap_words > 0);
    }

    #[test]
    fn misconfigured_overlap_still_advances() {
        let w = window_words(&vec!["w"; 30].join(" "), 10, 10);
        assert_eq!(w.len(), 3);
    }
}
