//! `govbot query passages`: the passages of bill text that best answer a question.
//!
//! Reads the keyword indexes `govbot index bills` writes (see `crate::index::bills::bm25`)
//! for the asked-for jurisdictions, and answers in one of two ways:
//!
//! 1. **By bill number.** If the question is a bill identifier ("HB 1376"), or contains one
//!    that some indexed bill has ("what does HB0002 do"), the answer is that bill's passages in
//!    order. Bill numbers are compared without case or spaces but never without zeros: Wyoming's
//!    HB0002 and Illinois' HB2 are different bills.
//! 2. **By words and by meaning (hybrid).** Otherwise two rankings are made and fused:
//!    - **BM25** (below): the question is split into terms with the same rule the index used, and
//!      every passage holding a term is scored.
//!    - **Meaning**: the question is turned into a vector with the model that made the passages'
//!      vectors (see `crate::index::bills::vectors`), and passages are ranked by cosine
//!      similarity, so "landlord raise rent" also finds "lessor may increase the rental amount".
//!
//!    The top [`DEPTH`] of each are fused by **Reciprocal Rank Fusion** (RRF): a passage at rank r
//!    in a list earns weight/(60 + r) from it, the meaning list's weight being 2. The fusion is
//!    done per bill (a bill's rank in a list is the rank of its best passage), so each bill comes
//!    back once, as its passage fused highest. These settings measured best overall on question
//!    sets over Illinois, California, Congress and Wyoming (Dec 2026).
//!
//!    Meaning is used only when every repo searched has all its vectors. Fusing a part would
//!    tilt the ranking: only passages with a vector earn the meaning share, and vectors are
//!    built in folder order, so at 10% done the top results were all early House bills and the
//!    best matches fell to ~90th (Illinois, Dec 2026). Until then, and with no model, the
//!    answer is BM25 alone (`mode: bm25`) and a caveat says why.
//!
//! **BM25**, for each query term in a passage:
//!
//! ```text
//! idf × f·(k1+1) / (f + k1·(1 − b + b·len/avglen))      k1 = 1.2, b = 0.75
//! idf = ln((N − df + 0.5)/(df + 0.5) + 1)
//! ```
//!
//! f is how often the term occurs in the passage, len its words, N the number of documents,
//! df how many hold the term. Rare words count for more (idf); a word repeated many times
//! stops adding much (k1); long passages are discounted (b). When several repos are searched,
//! N, df and the average length are summed across them first, so scores from different states
//! compare fairly. Each bill's identity line ("HB0002 · Fast Track Permits Act. · WY 2026") is
//! a document too, so words in a title count.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

use anyhow::{bail, Result};
use regex::Regex;
use serde_json::{json, Value};

use super::ocd::Jurisdiction;
use super::scan;
use crate::index::bills::corpus::substance_versions;
use crate::index::bills::bm25::{Bm25Index, DocKind};
use crate::index::bills::build::{index_state, IndexState};
use crate::index::bills::tokenize;
use crate::index::bills::vectors::{Embedder, Vectors};
use crate::index::store::{kind_dir, IndexKind};

const K1: f64 = 1.2;
const B: f64 = 0.75;
/// Passages returned when `--limit` isn't given.
pub const DEFAULT_LIMIT: usize = 10;
/// The most `--limit` allows. High because the accuracy checks rank thousands of passages to
/// find ten bills; a person or an AI wants ten.
pub const MAX_LIMIT: usize = 5000;

/// How many passages each ranking contributes to the fusion (or `--limit`, if larger).
pub const DEPTH: usize = 1000;
/// RRF's k: how quickly a lower rank stops counting.
const RRF_K: f64 = 60.0;
/// The meaning ranking's vote, against BM25's 1.
const DENSE_WEIGHT: f64 = 2.0;

/// One repo's index, opened, its vectors if any, and which state it belongs to.
struct Source {
    state: String,
    repo: String,
    index: Bm25Index,
    vectors: Option<Vectors>,
}

/// A passage found: which source, which document, and its scores (none for a bill-number match).
#[derive(Default)]
struct Hit {
    source: usize,
    doc: u32,
    bm25: Option<f64>,
    dense: Option<f32>,
    rrf: Option<f64>,
}

/// Loads the model that turns the question into a vector, when some repo has vectors.
/// `Ok(None)`: no model downloaded.
pub type EmbedderLoader<'a> = &'a dyn Fn() -> Result<Option<Box<dyn Embedder>>>;

/// Answers `text` over the indexes of `jurisdictions`. `index_root` is `<govbot_data>/index`.
pub fn run(
    repos_dir: &Path,
    index_root: &Path,
    jurisdictions: &[Jurisdiction],
    session: Option<&str>,
    text: &str,
    limit: usize,
    load_embedder: EmbedderLoader,
) -> Result<Value> {
    if text.trim().is_empty() {
        bail!("`query passages` needs --text, e.g. `govbot query passages --text \"landlord raise rent\"`.");
    }
    if limit == 0 || limit > MAX_LIMIT {
        bail!("--limit must be between 1 and {MAX_LIMIT}.");
    }

    let mut sources = Vec::new();
    let mut coverage = Vec::new();
    let mut caveats = Vec::new();
    for j in jurisdictions {
        let mut repos = Vec::new();
        let roots = scan::cloned_roots(repos_dir, j);
        if roots.is_empty() {
            caveats.push(format!("Nothing is downloaded for {}: run `govbot clone {}`.", j.locale, j.locale));
        }
        for (repo, _) in roots {
            let state = index_state(&repos_dir.join(&repo), &kind_dir(index_root, &repo, IndexKind::Bills));
            repos.push(state.row(&repo));
            let index = match state {
                // Made by another govbot version, or damaged: skip it, say so, answer from the rest.
                IndexState::Unreadable(e) => {
                    caveats.push(format!("{repo}'s search index can't be read, so its bills were not searched ({e})."));
                    continue;
                }
                IndexState::Missing => {
                    caveats.push(format!(
                        "{repo} has no search index yet, so its bills were not searched: run `govbot index bills`."
                    ));
                    continue;
                }
                IndexState::Outdated(index) => {
                    caveats.push(format!(
                        "{repo}'s search index is older than its data, so the newest bill text may be missing: run `govbot index bills`."
                    ));
                    index
                }
                IndexState::Ready(index) => index,
            };
            if index.meta.unreadable > 0 {
                caveats.push(format!(
                    "{repo}: {} bills' text files couldn't be read when the index was built, so those bills can't match here (`govbot index bills` names the first one).",
                    index.meta.unreadable
                ));
            }
            if index.meta.bills == 0 && index.meta.bills_without_text > 0 {
                caveats.push(format!(
                    "{repo} has {} bills but no bill text in this download yet (titles and summaries only), so nothing in it can match here; `govbot query` searches its titles.",
                    index.meta.bills_without_text
                ));
            }
            let vectors = match Vectors::open(index.dir()) {
                Ok(v) => v.filter(|v| v.meta.done > 0),
                Err(e) => {
                    caveats.push(format!("{repo}'s passage vectors can't be read ({e:#}); it is searched by keywords only."));
                    None
                }
            };
            sources.push(Source { state: j.locale.clone(), repo, index, vectors });
        }
        coverage.push(json!({ "jurisdiction": j.locale, "repos": repos }));
    }
    if sources.is_empty() {
        if coverage.iter().all(|c| c["repos"].as_array().is_none_or(|r| r.is_empty())) {
            let codes: Vec<&str> = jurisdictions.iter().map(|j| j.locale.as_str()).collect();
            if codes.is_empty() {
                bail!("Nothing is downloaded yet. Run `govbot clone <state>` first.");
            }
            bail!("Nothing is downloaded for {} yet. Run `govbot clone {}` first.", codes.join(", "), codes.join(" "));
        }
        bail!("None of the asked-for jurisdictions has a search index yet. Run `govbot index bills` first.");
    }

    let in_session = |s: &Source, bill: u32| -> bool {
        let Some(want) = session else { return true };
        let b = s.index.bill(bill);
        b.session == want || session_folder(&b.path) == Some(want)
    };

    let (mode, matched, mut hits) = match identifier_match(&sources, text, &in_session) {
        Some((id, hits)) => ("identifier", Some(id), hits),
        None => {
            let bm25 = rank_bm25(&sources, &tokenize(text), &in_session)?;
            let depth = DEPTH.max(limit);
            match rank_dense(&mut sources, text, depth, &in_session, load_embedder, &mut caveats)? {
                Some(dense) => ("hybrid", None, fuse(&sources, bm25, dense, depth)),
                // Keywords alone: the same one passage per bill, in BM25's order (RRF over one list
                // keeps its order), with no fused score to report.
                None => {
                    let mut per_bill = fuse(&sources, bm25, Vec::new(), depth);
                    per_bill.iter_mut().for_each(|h| h.rrf = None);
                    ("bm25", None, per_bill)
                }
            }
        }
    };

    let total = hits.len();
    hits.truncate(limit);
    let mut results = Vec::with_capacity(hits.len());
    // The bill's official page, read from its metadata.json once per bill returned.
    let mut source_urls = HashMap::new();
    // Whether the bill's text file says its strikethrough/underline was lost, once per bill.
    let mut redlines = HashMap::new();
    for hit in &hits {
        let s = &sources[hit.source];
        let doc = s.index.doc(hit.doc)?;
        let bill = s.index.bill(doc.bill);
        let source_url = source_urls
            .entry((hit.source, doc.bill))
            .or_insert_with(|| official_source_url(repos_dir, &s.repo, &bill.path))
            .clone();
        let redline = *redlines.entry((hit.source, doc.bill)).or_insert_with(|| lost_redline(repos_dir, &s.repo, &bill.path));
        results.push(json!({
            "state": s.state,
            "session": bill.session,
            "id": bill.identifier,
            "bill": bill_folder(&bill.path),
            "title": bill.title,
            "kind": match doc.kind { DocKind::Identity => "identity", DocKind::Passage => "passage" },
            "section": doc.section,
            "text": doc.body,
            "redline": redline,
            "scores": { "bm25": hit.bm25, "dense": hit.dense, "rrf": hit.rrf },
            "citation": {
                "repo": s.repo,
                "commit": s.index.meta.commit.as_deref().map(scan::short_sha),
                "path": bill.path,
                "source_url": source_url,
            },
        }));
    }

    let lost = results.iter().filter(|r| r["redline"] == true).count();
    if lost > 0 {
        caveats.push(format!(
            "{lost} of these passages {} from a document that marks changes with strikethrough and underline (\"redline\": true). Plain text loses that, so deleted and added words run together (\"fourth Monday in May March 1\"): don't quote such a phrase as the law, and point to the official page for what changed.",
            if lost == 1 { "comes" } else { "come" }
        ));
    }
    match matched {
        Some(id) => caveats.push(format!("Matched {id:?} as a bill number, so these are that bill's passages in order, not ranked by relevance.")),
        None if total == 0 => caveats.push("No indexed bill text contains any word of the question.".to_string()),
        None if mode == "hybrid" => caveats.push(format!(
            "Ranked by keywords (BM25) and by meaning, fused by Reciprocal Rank Fusion (k=60, meaning counts double, top {} of each); one passage per bill.",
            DEPTH.max(limit)
        )),
        None => caveats.push(format!("Ranked by keywords (BM25), top {} passages; one passage per bill.", DEPTH.max(limit))),
    }
    caveats.push(
        "Passages are excerpts of each bill's most final version (enrolled, else engrossed, else introduced); amendments are not searched."
            .to_string(),
    );

    Ok(json!({
        "query": {
            "type": "passages",
            "text": text,
            "jurisdictions": jurisdictions.iter().map(|j| j.locale.clone()).collect::<Vec<_>>(),
            "session": session,
            "mode": mode,
        },
        "results": results,
        "truncation": { "returned": results.len(), "total_matching": total, "limit": limit },
        "coverage": coverage,
        "caveats": caveats,
    }))
}

/// Scores every passage and identity line holding a query term; best first, ties in index
/// order so the same question always gives the same answer.
fn rank_bm25(sources: &[Source], terms: &[String], in_session: &dyn Fn(&Source, u32) -> bool) -> Result<Vec<Hit>> {
    let n: u64 = sources.iter().map(|s| u64::from(s.index.meta.docs)).sum();
    if n == 0 {
        return Ok(Vec::new());
    }
    let total_words: u64 = sources.iter().map(|s| s.index.meta.total_words).sum();
    let avg_len = total_words as f64 / n as f64;

    // A term typed twice counts once: idf is about the bills, not the question.
    let mut seen = HashSet::new();
    let unique: Vec<&String> = terms.iter().filter(|t| seen.insert(t.as_str())).collect();

    // One score per document; 0 means no query term (a real match always scores above 0).
    let mut scores: Vec<Vec<f64>> = sources.iter().map(|s| vec![0.0; s.index.meta.docs as usize]).collect();
    for term in unique {
        let df: u64 = sources.iter().map(|s| u64::from(s.index.df(term))).sum();
        if df == 0 {
            continue;
        }
        let idf = ((n as f64 - df as f64 + 0.5) / (df as f64 + 0.5) + 1.0).ln();
        for (i, s) in sources.iter().enumerate() {
            for (doc, freq) in s.index.postings(term)? {
                let f = f64::from(freq);
                let len = f64::from(s.index.doc_len(doc));
                let tf = f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * len / avg_len));
                scores[i][doc as usize] += idf * tf;
            }
        }
    }

    let mut hits = Vec::new();
    for (i, per_doc) in scores.into_iter().enumerate() {
        let s = &sources[i];
        for (doc, score) in per_doc.into_iter().enumerate() {
            let doc = doc as u32;
            if score > 0.0 && session_filter_passes(s, doc, in_session) {
                hits.push(Hit { source: i, doc, bm25: Some(score), ..Default::default() });
            }
        }
    }
    hits.sort_unstable_by(|a, b| {
        b.bm25.partial_cmp(&a.bm25).unwrap_or(std::cmp::Ordering::Equal).then((a.source, a.doc).cmp(&(b.source, b.doc)))
    });
    Ok(hits)
}

/// The `depth` passages closest in meaning to `text`, across every source with vectors, best
/// first (ties to the earlier source, then document). `None` when no source has vectors or the
/// model isn't there, after adding a caveat saying why.
fn rank_dense(
    sources: &mut [Source],
    text: &str,
    depth: usize,
    in_session: &dyn Fn(&Source, u32) -> bool,
    load_embedder: EmbedderLoader,
    caveats: &mut Vec<String>,
) -> Result<Option<Vec<Hit>>> {
    // Repos with bill text whose vectors aren't all made (a repo with no text needs none).
    let unfinished: Vec<String> = sources
        .iter()
        .filter(|s| s.index.meta.docs > 0)
        .filter_map(|s| match &s.vectors {
            None => Some(format!("{} (none yet)", s.repo)),
            Some(v) if v.meta.done < v.meta.docs => Some(format!("{} ({} of {})", s.repo, v.meta.done, v.meta.docs)),
            Some(_) => None,
        })
        .collect();
    if !unfinished.is_empty() {
        caveats.push(format!(
"Searched by keywords only: search by meaning waits until every passage searched has a vector, and these don't yet: {}. Passages that say the same thing in other words are missed until `govbot index bills` finishes them.",
            unfinished.join(", ")
        ));
        return Ok(None);
    }
    if sources.iter().all(|s| s.vectors.is_none()) {
        return Ok(None); // no bill text anywhere
    }
    // A model that is missing or won't load or run (a damaged model.onnx) costs meaning search,
    // never the answer: the keyword index is complete without it.
    let mut embedder = match load_embedder() {
        Ok(Some(e)) => e,
        Ok(None) => {
            caveats.push("Searched by keywords only: the embedding model isn't downloaded (`govbot index bills` downloads it).".to_string());
            return Ok(None);
        }
        Err(e) => {
            caveats.push(format!("Searched by keywords only: the embedding model couldn't be loaded ({e:#})."));
            return Ok(None);
        }
    };
    let (q, cut) = match embedder.embed(&[text]) {
        Ok(out) => out,
        Err(e) => {
            caveats.push(format!("Searched by keywords only: the embedding model failed on the question ({e:#})."));
            return Ok(None);
        }
    };
    let query = q.into_iter().next().unwrap_or_default();
    if !cut.is_empty() {
        caveats.push("The question was longer than the model reads (256 tokens); its meaning was taken from the start.".to_string());
    }
    // Vectors from another model can't be compared with this question's, so the same rule.
    let other: Vec<String> = sources
        .iter()
        .filter_map(|s| s.vectors.as_ref().filter(|v| v.meta.model != embedder.model() || v.meta.dims != embedder.dims()).map(|v| format!("{} ({})", s.repo, v.meta.model)))
        .collect();
    if !other.is_empty() {
        caveats.push(format!("Searched by keywords only: the passage vectors of {} were made by another model than {}.", other.join(", "), embedder.model()));
        return Ok(None);
    }

    let mut hits = Vec::new();
    for (i, source) in sources.iter_mut().enumerate() {
        let Some(mut v) = source.vectors.take() else { continue };
        let (repo, meta) = (source.repo.clone(), v.meta.clone());
        if meta.truncated > 0 {
            caveats.push(format!(
                "{} of {repo}'s passages were longer than the model reads; their meaning comes from their start.",
                meta.truncated
            ));
        }
        let s: &Source = source;
        let found = v.top_k(&query, depth, &|doc| session_filter_passes(s, doc, in_session))?;
        hits.extend(found.into_iter().map(|(doc, score)| Hit { source: i, doc, dense: Some(score), ..Default::default() }));
        source.vectors = Some(v);
    }
    hits.sort_by(|a, b| b.dense.partial_cmp(&a.dense).unwrap_or(std::cmp::Ordering::Equal).then((a.source, a.doc).cmp(&(b.source, b.doc))));
    hits.truncate(depth);
    Ok(Some(hits))
}

/// The bill a document belongs to (bills' documents are contiguous).
fn bill_of(s: &Source, doc: u32) -> u32 {
    let bills = s.index.bills();
    bills.partition_point(|b| b.first_doc <= doc).saturating_sub(1) as u32
}

/// Weighted Reciprocal Rank Fusion of ranked lists of keys:
/// a key at rank r (1-based, its first place in the list) earns weight/(k + r). Best first; a
/// tie goes to the key ranked better in the first list, then the second (a missing rank is
/// worst).
fn rrf<K: Copy + Eq + std::hash::Hash + Ord>(lists: &[Vec<K>], weights: &[f64]) -> Vec<(K, f64)> {
    let mut fused: std::collections::HashMap<K, (f64, Vec<usize>)> = std::collections::HashMap::new();
    for (li, list) in lists.iter().enumerate() {
        let mut rank = 0;
        for &key in list {
            let entry = fused.entry(key).or_insert_with(|| (0.0, vec![0; lists.len()]));
            if entry.1[li] != 0 {
                continue;
            }
            rank += 1;
            entry.1[li] = rank;
            entry.0 += weights[li] / (RRF_K + rank as f64);
        }
    }
    let mut out: Vec<(K, f64, Vec<usize>)> = fused.into_iter().map(|(k, (s, r))| (k, s, r)).collect();
    out.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| {
                for (ra, rb) in a.2.iter().zip(&b.2) {
                    match (ra, rb) {
                        (x, y) if x == y => continue,
                        (0, _) => return std::cmp::Ordering::Greater,
                        (_, 0) => return std::cmp::Ordering::Less,
                        (x, y) => return x.cmp(y),
                    }
                }
                std::cmp::Ordering::Equal
            })
            .then(a.0.cmp(&b.0))
    });
    out.into_iter().map(|(k, s, _)| (k, s)).collect()
}

/// Fuses the BM25 and meaning rankings per bill (see the module docs): each bill once, with the
/// bill's fused score, shown as its passage that fused highest. A bill's identity line is shown
/// only when none of its passages ranked at all: the line holds no bill text, and a bill found by
/// its title ("Renters' property tax relief") shows its best BM25 passage instead, from below
/// the fusion depth if need be. The bills and their order are RRF's either way.
fn fuse(sources: &[Source], mut bm25: Vec<Hit>, dense: Vec<Hit>, depth: usize) -> Vec<Hit> {
    let deeper = bm25.split_off(depth.min(bm25.len()));
    let docs = |hits: &[Hit]| hits.iter().map(|h| (h.source, h.doc)).collect::<Vec<_>>();
    let bills = |hits: &[Hit]| hits.iter().map(|h| (h.source, bill_of(&sources[h.source], h.doc))).collect::<Vec<_>>();
    let weights = [1.0, DENSE_WEIGHT];
    let by_doc = rrf(&[docs(&bm25), docs(&dense)], &weights);
    let by_bill = rrf(&[bills(&bm25), bills(&dense)], &weights);
    let bill_key = |source: usize, doc: u32| (source, bill_of(&sources[source], doc));
    let is_identity = |source: usize, doc: u32| sources[source].index.bills()[bill_of(&sources[source], doc) as usize].first_doc == doc;

    let mut best = HashMap::new();
    let mut identity = HashMap::new();
    for ((source, doc), _) in &by_doc {
        let target = if is_identity(*source, *doc) { &mut identity } else { &mut best };
        target.entry(bill_key(*source, *doc)).or_insert((*source, *doc));
    }
    let mut bm25_score: HashMap<_, _> = bm25.iter().map(|h| ((h.source, h.doc), h.bm25)).collect();
    // Bills that ranked only by their identity line: their best passage below the depth, if any.
    let mut wanted: HashSet<_> = identity.keys().filter(|b| !best.contains_key(*b)).copied().collect();
    for h in &deeper {
        if wanted.is_empty() {
            break;
        }
        if !is_identity(h.source, h.doc) && wanted.remove(&bill_key(h.source, h.doc)) {
            best.insert(bill_key(h.source, h.doc), (h.source, h.doc));
            bm25_score.insert((h.source, h.doc), h.bm25);
        }
    }
    let dense_score: HashMap<_, _> = dense.iter().map(|h| ((h.source, h.doc), h.dense)).collect();
    by_bill
        .into_iter()
        .map(|(bill, score)| {
            let (source, doc) = best.get(&bill).or_else(|| identity.get(&bill)).copied().expect("every fused bill has a document");
            Hit {
                source,
                doc,
                bm25: bm25_score.get(&(source, doc)).copied().flatten(),
                dense: dense_score.get(&(source, doc)).copied().flatten(),
                rrf: Some(score),
            }
        })
        .collect()
}

/// Whether document `doc`'s bill is in the asked-for session. Reads the document's bill
/// number from disk only when a session was asked for.
fn session_filter_passes(s: &Source, doc: u32, in_session: &dyn Fn(&Source, u32) -> bool) -> bool {
    in_session(s, bill_of(s, doc))
}

/// Bill-shaped words in a question: 1 to 8 letters, an optional space, 1 to 6 digits
/// ("HB0002", "SB 575", "HJRES 5"). A shape only: a candidate counts when a bill has it, and
/// inside a longer question only when [`bill_like`] too.
static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)\b[a-z]{1,8}\s?[0-9]{1,6}\b").expect("valid regex"));

/// Whether a bill-shaped word inside a longer question reads as a bill number rather than
/// ordinary words: two or more letters ("SB 575", "hb2"), or one capital letter ("S 1018",
/// "A30"), except "A" or "I" opening the question, which is English ("A 30 day notice").
/// Lowercase "a 30 day notice" and "what's 1" are words, not New York's A30 or Congress's S1.
/// A question that is only a bill number ("a 30") is matched whole, without this.
fn bill_like(candidate: &str, at_start: bool) -> bool {
    let letters: Vec<char> = candidate.chars().take_while(char::is_ascii_alphabetic).collect();
    match letters[..] {
        [c] => c.is_ascii_uppercase() && !(at_start && matches!(c, 'A' | 'I')),
        _ => letters.len() >= 2,
    }
}

fn normalize_identifier(s: &str) -> String {
    s.split_whitespace().collect::<String>().to_lowercase()
}

/// The bill-number answer (see the module docs): the matched text and the passages of every
/// bill with that identifier, taking turns so one long bill can't hide the others.
fn identifier_match(sources: &[Source], text: &str, in_session: &dyn Fn(&Source, u32) -> bool) -> Option<(String, Vec<Hit>)> {
    let whole = std::iter::once(text.to_string());
    let opening = text.len() - text.trim_start().len();
    let found = IDENTIFIER.find_iter(text).filter(|m| bill_like(m.as_str(), m.start() == opening)).map(|m| m.as_str().to_string());
    for candidate in whole.chain(found) {
        let wanted = normalize_identifier(&candidate);
        if wanted.is_empty() {
            continue;
        }
        let mut bills: Vec<Vec<Hit>> = Vec::new();
        for (i, s) in sources.iter().enumerate() {
            for (b, bill) in s.index.bills().iter().enumerate() {
                if normalize_identifier(&bill.identifier) == wanted && in_session(s, b as u32) {
                    bills.push(s.index.passages_of(b as u32).map(|doc| Hit { source: i, doc, ..Default::default() }).collect());
                }
            }
        }
        if bills.iter().all(Vec::is_empty) {
            continue;
        }
        let mut hits = Vec::new();
        let longest = bills.iter().map(Vec::len).max().unwrap_or(0);
        let mut iters: Vec<_> = bills.into_iter().map(Vec::into_iter).collect();
        for _ in 0..longest {
            hits.extend(iters.iter_mut().filter_map(Iterator::next));
        }
        return Some((candidate.trim().to_string(), hits));
    }
    None
}

/// The official page of the bill whose text file is `path` (relative to the repo, `:` names),
/// from the bill's metadata.json, as `query bills` gives it; `None` if it can't be read.
fn official_source_url(repos_dir: &Path, repo: &str, path: &str) -> Option<String> {
    // The bill's folder: before `/files/`, else the cited file's own folder (substance.jsonl).
    let bill_dir = path.split_once("/files/").map(|(d, _)| d).or_else(|| path.rsplit_once('/').map(|(d, _)| d))?;
    // The path is the index's, built from data: stay inside the repo, never through a link.
    let file = crate::index::bills::corpus::confined_in_repo(&repos_dir.join(repo), &format!("{bill_dir}/metadata.json"))?;
    let raw = std::fs::read(file).ok()?;
    scan::official_source_url(&serde_json::from_slice(&raw).ok()?)
}

/// Whether the text file at `path` says its source marked changes with strikethrough and
/// underline, which plain text loses (`Visual Markup Detected` in its header, see
/// `extracted_text`). Reads only the start of the file, where the header is; `false` if
/// it can't be read.
fn lost_redline(repos_dir: &Path, repo: &str, path: &str) -> bool {
    use std::io::Read;
    let repo_root = repos_dir.join(repo);
    // The path is the index's, built from data: never read outside the repo or through a link.
    let Some(full) = crate::index::bills::corpus::confined_in_repo(&repo_root, path) else { return false };
    // A bill read from substance.jsonl cites its original (or that file); the line says whether
    // it was a redline, whether or not the original is on `main` (older layouts have both).
    if !path.ends_with("_extracted.txt") {
        let bill_dir = path.split_once("/files/").map(|(d, _)| d).or_else(|| path.rsplit_once('/').map(|(d, _)| d));
        if let Some(bill_dir) = bill_dir.map(|d| repo_root.join(crate::layout::on_disk(d))) {
            let has_substance = std::fs::symlink_metadata(bill_dir.join("substance.jsonl")).is_ok_and(|m| m.is_file());
            if has_substance {
                let (versions, _) = substance_versions(&bill_dir, &repo_root);
                let mut named = versions.iter().filter(|v| v.text_path == full).peekable();
                if named.peek().is_some() {
                    return named.any(|v| v.redline);
                }
            }
        }
    }
    // A real file only, never through a symbolic link (as the index reads them).
    if !std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(file) = std::fs::File::open(full) else { return false };
    let mut head = Vec::with_capacity(HEADER_BYTES);
    if file.take(HEADER_BYTES as u64).read_to_end(&mut head).is_err() {
        return false;
    }
    crate::index::bills::extracted_text::parse(&String::from_utf8_lossy(&head)).visual_markup
}

/// More than any header seen (Congress's longest wrapped title is under 2 KB).
const HEADER_BYTES: usize = 16 * 1024;

/// "country:us/state:wy/sessions/2026/bills/HB0002/files/x.txt" → "HB0002".
fn bill_folder(path: &str) -> &str {
    path.split_once("/bills/").and_then(|(_, rest)| rest.split('/').next()).unwrap_or("")
}

/// "country:us/state:wy/sessions/2026/bills/..." → "2026".
fn session_folder(path: &str) -> Option<&str> {
    path.split_once("/sessions/").and_then(|(_, rest)| rest.split('/').next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_bill_shaped_words() {
        let found: Vec<_> = IDENTIFIER.find_iter("show me HB0002, SB 575 and HJRES 5 in chapter 13").map(|m| m.as_str()).collect();
        assert_eq!(found, ["HB0002", "SB 575", "HJRES 5", "chapter 13"]);
        let bills: Vec<_> = found.into_iter().filter(|c| bill_like(c, false)).collect();
        assert_eq!(bills, ["HB0002", "SB 575", "HJRES 5", "chapter 13"], "two letters or more stay");
        for words in ["a 30", "s 5", "s5"] {
            assert!(!bill_like(words, false), "{words}");
        }
        assert!(!bill_like("A 30", true) && !bill_like("I 90", true), "English at the start");
        assert!(bill_like("S 1018", false) && bill_like("S 1018", true) && bill_like("A30", false) && bill_like("hb 2", true));
        assert_eq!(normalize_identifier(" HB  0002 "), "hb0002");
        assert_ne!(normalize_identifier("HB2"), normalize_identifier("HB0002"));
    }

    use crate::index::bills::bm25::{BillEntry, DocEntry, Meta, Writer};

    /// An index of one bill whose passages have these words (each word one term).
    fn index_of(dir: &Path, passages: &[&str]) -> Source {
        index_of_bill(dir, "HB1", passages)
    }

    fn index_of_bill(dir: &Path, identifier: &str, passages: &[&str]) -> Source {
        let mut w = Writer::create(dir, 1 << 20).unwrap();
        let bill = BillEntry {
            identifier: identifier.into(),
            session: "2026".into(),
            title: String::new(),
            path: "country:us/state:wy/sessions/2026/bills/HB1/files/x.txt".into(),
            first_doc: 0,
        };
        let b = w.add_bill(&bill).unwrap();
        for p in passages {
            let terms: Vec<String> = p.split_whitespace().map(str::to_string).collect();
            let doc = DocEntry { kind: DocKind::Passage, bill: b, section: String::new(), body: p.to_string() };
            w.add_doc(&doc, terms.len(), &terms).unwrap();
        }
        let meta = Meta {
            format: 0,
            repo: "r".into(),
            jurisdiction: "wy".into(),
            commit: None,
            key: String::new(),
            bills: 0,
            bills_without_text: 0,
            unreadable: 0,
            docs: 0,
            total_words: 0,
            terms: 0,
            chunk_target_words: 110,
            chunk_overlap_words: 22,
            chunker: crate::index::bills::chunk::CHUNKER_VERSION,
            built_at: String::new(),
        };
        w.finish(meta).unwrap();
        Source { state: "wy".into(), repo: "r".into(), index: Bm25Index::open(dir).unwrap(), vectors: None }
    }

    fn all(_: &Source, _: u32) -> bool {
        true
    }

    /// New York's Assembly bill A30 is asked for by number, never by "a 30 day notice".
    #[test]
    fn words_that_look_like_a_bill_number_are_searched_as_words() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = [index_of_bill(&tmp.path().join("i"), "A30", &["A30 title line", "rent notice"])];
        assert!(identifier_match(&sources, "can my landlord give a 30 day notice", &all).is_none());
        assert!(identifier_match(&sources, "A 30 day notice", &all).is_none());
        assert_eq!(identifier_match(&sources, "a 30", &all).unwrap().0, "a 30", "the whole question is a bill number");
        assert_eq!(identifier_match(&sources, "what does A30 do", &all).unwrap().0, "A30");
        assert_eq!(identifier_match(&sources, "show me A 30", &all).unwrap().0, "A 30", "how Congress's S 1018 is written");
    }

    fn scores(sources: &[Source], query: &str) -> Vec<(usize, u32, f64)> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_string).collect();
        rank_bm25(sources, &terms, &all).unwrap().into_iter().map(|h| (h.source, h.doc, h.bm25.unwrap())).collect()
    }

    /// A hand-worked example: documents "rent", "rent rent", "other"; N = 3, average
    /// length 4/3, "rent" in 2 of them. The expected numbers come from the formula written out.
    #[test]
    fn scores_match_the_formula_worked_by_hand() {
        let tmp = tempfile::tempdir().unwrap();
        let s = index_of(&tmp.path().join("i"), &["rent", "rent rent", "other"]);
        let idf = ((3.0 - 2.0 + 0.5) / (2.0 + 0.5) + 1.0_f64).ln();
        let tf1 = 1.0 * 2.2 / (1.0 + 1.2 * (0.25 + 0.75 * 1.0 / (4.0 / 3.0)));
        let tf2 = 4.4 / 3.65; // 2·2.2 / (2 + 1.2·(0.25 + 0.75·2/(4/3)))
        let got = scores(&[s], "rent rent"); // a repeated query word counts once
        assert_eq!(got.len(), 2, "the document without \"rent\" is not a match");
        assert_eq!((got[0].1, got[1].1), (1, 0));
        assert!((got[0].2 - idf * tf2).abs() < 1e-9, "{got:?}");
        assert!((got[1].2 - idf * tf1).abs() < 1e-9, "{got:?}");
        assert!(scores(&[], "rent").is_empty());
    }

    /// Two repos are scored with their counts added together, so splitting documents across
    /// repos changes no score: a bill in a small state doesn't win by its state being small.
    #[test]
    fn several_repos_score_as_one() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = ["rent control", "rent rent lease", "lease terms", "other words here", "rent"];
        let one = scores(&[index_of(&tmp.path().join("one"), &docs)], "rent lease");
        let split = [index_of(&tmp.path().join("a"), &docs[..2]), index_of(&tmp.path().join("b"), &docs[2..])];
        let two: Vec<(usize, u32, f64)> = scores(&split, "rent lease")
            .into_iter()
            .map(|(source, doc, score)| (0, doc + if source == 1 { 2 } else { 0 }, score))
            .collect();
        assert_eq!(one.len(), two.len());
        for (a, b) in one.iter().zip(&two) {
            assert_eq!(a.1, b.1);
            assert!((a.2 - b.2).abs() < 1e-12, "{one:?} vs {two:?}");
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    /// Worked cases at k = 60.
    #[test]
    fn rrf_matches_worked_cases() {
        let one = [1.0, 1.0];
        // Being in both lists beats topping one.
        let got = rrf(&[vec!["x", "shared"], vec!["y", "shared"]], &one);
        assert_eq!(got[0].0, "shared");
        assert!(near(got[0].1, 2.0 / 62.0) && near(got[1].1, 1.0 / 61.0));
        // An equal score goes to the key ranked in the first list; swapping the lists swaps it.
        assert_eq!(rrf(&[vec!["a"], vec!["b"]], &one).iter().map(|x| x.0).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(rrf(&[vec!["b"], vec!["a"]], &one).iter().map(|x| x.0).collect::<Vec<_>>(), ["b", "a"]);
        // A repeat counts once and takes no rank.
        let got = rrf(&[vec!["a", "a", "b"]], &[1.0]);
        assert!(near(got[1].1, 1.0 / 62.0), "{got:?}");
        // Weights: the second list's vote counts double.
        let got = rrf(&[vec!["a", "b"], vec!["b"]], &[1.0, 2.0]);
        assert_eq!(got[0].0, "b");
        assert!(near(got[0].1, 1.0 / 62.0 + 2.0 / 61.0) && near(got[1].1, 1.0 / 61.0));
        // BM25's first equals meaning's 62nd (1/61 = 2/122): the tie goes to BM25's.
        let dense: Vec<u32> = (100..162).collect();
        let got = rrf(&[vec![7u32], dense], &[1.0, 2.0]);
        let (pos7, pos161) = (got.iter().position(|x| x.0 == 7).unwrap(), got.iter().position(|x| x.0 == 161).unwrap());
        assert!(got[pos7].1 == got[pos161].1 && pos7 < pos161);
    }

    #[test]
    fn reads_folders_from_a_path() {
        let p = "country:us/state:ca/sessions/20252026/bills/AB1/files/AB1_extracted.txt";
        assert_eq!(bill_folder(p), "AB1");
        assert_eq!(session_folder(p), Some("20252026"));
    }
}
