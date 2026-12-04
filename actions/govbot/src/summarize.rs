//! `govbot summarize`: one-sentence AI summaries of bills, kept in `summaries.json`
//! ([`crate::summary`] is the file format and how readers show it).
//!
//! This module is the plumbing that doesn't care which model runs: choosing the bills, what
//! the model reads (extracted bill text, else the official abstract, else nothing), the
//! prompt and its size budget, reading the model's JSON back, checking it, and the cache
//! (a bill is re-run only when the text it was given, the prompt version or the model changed).
//! The model itself sits behind [`Backend`]; the only backend so far is [`FakeBackend`],
//! which needs no model and makes the whole path testable.
//!
//! The prompt budget follows what Frankie Sanchez's CHN-SocialMedia-Govbot-Main (MIT) measured
//! for gemma3:4b: it answers nothing, without an error, once the total prompt passes about
//! 21,000 characters, so the whole prompt (instructions + notes + bill) is held to 17,000 and
//! the bill gets what is left, never less than 1,500.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Instant;

use anyhow::{bail, Result};
use chrono::{SecondsFormat, Utc};
use serde_json::Value;

use crate::embeddings::hash_text;
use crate::query::scan::{self, BillRecord, ControlFlow};
use crate::query::{Jurisdiction, TagScores};
use crate::summary::{self, SummaryEntry, REASON_NO_TEXT, SOURCE_ABSTRACT, SOURCE_TEXT};

/// Bumped whenever [`SYSTEM_PROMPT`] or the way the prompt is built changes: every stored
/// summary was written under an older prompt, so the next run rewrites them.
pub const PROMPT_VERSION: u32 = 1;
/// The whole prompt, in characters.
pub const MAX_PROMPT_CHARS: usize = 17_000;
/// The bill text is never given less than this, whatever the instructions and notes weigh.
pub const MIN_TEXT_CHARS: usize = 1_500;
/// The official abstract, when it rides along as a note beside the bill text.
const MAX_ABSTRACT_NOTE: usize = 1_500;
const MAX_HEADLINE: usize = 120;
const MAX_SUMMARY: usize = 500;
/// Three failures in a row mean the model is down, not that three bills are hard.
const MAX_CONSECUTIVE_FAILURES: usize = 3;
/// The file is rewritten (atomically) this often during a long run, and at the end.
const SAVE_EVERY: usize = 10;

pub const SYSTEM_PROMPT: &str = "\
You write a short plain-English summary of one legislative bill for a general reader.
Rules:
- Use only what the bill text below says. Never add facts, numbers, names or reasons that are not in it.
- Describe what the bill does and who it affects, in plain words. No legal jargon; spell out acronyms.
- Stay strictly neutral. No praise, no criticism, no predictions, no talk of what is at stake.
- If the text is only a fragment, say what that fragment does and nothing more.
- Answer with JSON only, exactly: {\"headline\": \"...\", \"summary\": \"...\"}
- headline: at most 12 words. summary: one sentence of at most 45 words.";

/// What the model is given.
#[derive(Debug, Clone)]
pub struct Prompt {
    pub system: String,
    pub user: String,
    /// The bill text inside `user` (a real model never reads this field; the fake backend does).
    pub text: String,
}

/// A model. `complete` returns the model's raw answer, which should be the JSON the prompt asks for.
pub trait Backend {
    /// The model's name, recorded in each summary and part of the cache key.
    fn model(&self) -> String;
    fn complete(&self, prompt: &Prompt) -> Result<String>;
}

/// No model: the headline is the bill's first words, the summary its first sentence. For
/// tests and for trying the plumbing; its output says nothing about the bill.
pub struct FakeBackend;

impl Backend for FakeBackend {
    fn model(&self) -> String {
        "fake".into()
    }

    fn complete(&self, prompt: &Prompt) -> Result<String> {
        let squashed = prompt.text.split_whitespace().collect::<Vec<_>>().join(" ");
        let sentence = match squashed.find(". ") {
            Some(end) => &squashed[..=end],
            None => squashed.as_str(),
        };
        let sentence: String = sentence.chars().take(200).collect();
        let headline: String = squashed.split(' ').take(8).collect::<Vec<_>>().join(" ");
        Ok(serde_json::json!({ "headline": headline, "summary": sentence }).to_string())
    }
}

/// What the model reads for one bill.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub source: &'static str,
    pub text: String,
}

/// The extracted bill text if there is any (`bill_content_*_extracted.txt`, the newest version
/// by file name), else the official abstract, else nothing. Never the title alone.
pub fn material_for(bill: &BillRecord) -> Option<Material> {
    if let Some(text) = extracted_text(&bill.dir) {
        return Some(Material { source: SOURCE_TEXT, text });
    }
    let abstract_text = bill.abstract_text()?;
    (!abstract_text.trim().is_empty()).then_some(Material { source: SOURCE_ABSTRACT, text: abstract_text })
}

fn extracted_text(dir: &Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("bill_content_") && name.ends_with("_extracted.txt"))
        .collect();
    names.sort();
    let text = String::from_utf8_lossy(&std::fs::read(dir.join(names.last()?)).ok()?).into_owned();
    (!text.trim().is_empty()).then_some(text)
}

/// The prompt for a bill, and the text it actually contains.
#[derive(Debug, Clone)]
pub struct Built {
    pub prompt: Prompt,
    pub chars_read: usize,
    pub truncated: bool,
}

/// Instructions + notes + the bill, held to `max_total` characters (but the bill gets at least
/// [`MIN_TEXT_CHARS`]). A long bill is cut at a word boundary and `truncated` says so.
pub fn build_prompt(bill: &BillRecord, material: &Material, max_total: usize) -> Built {
    let mut notes = format!("Bill: {} ({})\nTitle: {}\n", bill.identifier, bill.jurisdiction_name().unwrap_or_else(|| bill.jurisdiction.locale.clone()), bill.title());
    if let Some((date, description)) = bill.latest_action() {
        notes.push_str(&format!("Latest action ({date}): {description}\n"));
    }
    if material.source == SOURCE_TEXT {
        if let Some(abstract_text) = bill.abstract_text().filter(|a| !a.trim().is_empty()) {
            notes.push_str(&format!("Official abstract: {}\n", cut(&abstract_text, MAX_ABSTRACT_NOTE).0));
        }
    }
    let framing = "\nBill text:\n".len();
    let room = max_total
        .saturating_sub(SYSTEM_PROMPT.chars().count() + notes.chars().count() + framing)
        .max(MIN_TEXT_CHARS);
    let (text, truncated) = cut(&material.text, room);
    let user = format!("{notes}\nBill text:\n{text}");
    Built {
        chars_read: text.chars().count(),
        truncated,
        prompt: Prompt { system: SYSTEM_PROMPT.to_string(), user, text },
    }
}

/// The first `max` characters, ended at a word boundary when it cuts. Whitespace runs inside
/// the text are kept as they are (the text is already extracted prose).
fn cut(text: &str, max: usize) -> (String, bool) {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max {
        return (trimmed.to_string(), false);
    }
    let head: String = trimmed.chars().take(max).collect();
    let end = head.rfind(char::is_whitespace).filter(|&i| i > max / 2).unwrap_or(head.len());
    (head[..end].trim_end().to_string(), true)
}

/// A model's answer, checked.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed {
    Ok { headline: String, summary: String },
    /// Why it was not kept.
    Rejected(String),
}

/// Reads the JSON a model answered with (a ```json fence is tolerated) and checks it: both
/// fields present and short, and every number in the summary appears in what the model was
/// given. A summary that fails is dropped rather than stored, because a plausible wrong figure
/// is worse than no summary.
pub fn parse_answer(raw: &str, source_text: &str) -> Parsed {
    let body = raw.trim();
    let body = body.strip_prefix("```json").or_else(|| body.strip_prefix("```")).unwrap_or(body);
    let body = body.strip_suffix("```").unwrap_or(body).trim();
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return Parsed::Rejected("the model's answer was not JSON".into());
    };
    let field = |name: &str| value.get(name).and_then(Value::as_str).map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    let (headline, summary) = (field("headline"), field("summary"));
    if summary.is_empty() {
        return Parsed::Rejected("the model's answer had no summary".into());
    }
    if headline.is_empty() {
        return Parsed::Rejected("the model's answer had no headline".into());
    }
    if headline.chars().count() > MAX_HEADLINE || summary.chars().count() > MAX_SUMMARY {
        return Parsed::Rejected("the headline or summary was too long".into());
    }
    if let Some(number) = invented_number(&summary, source_text).or_else(|| invented_number(&headline, source_text)) {
        return Parsed::Rejected(format!("the summary has the number {number}, which is not in the bill"));
    }
    Parsed::Ok { headline, summary }
}

/// The first number in `answer` that the source does not contain (digits, with `,` and `.`
/// inside, so `1,200` and `3.5` are one number each).
fn invented_number(answer: &str, source: &str) -> Option<String> {
    let number = regex::Regex::new(r"\d[\d,]*(?:\.\d+)?").expect("static regex");
    let found = number
        .find_iter(answer)
        .map(|m| m.as_str().trim_end_matches([',', '.']).to_string())
        .find(|n| !source.contains(n.as_str()));
    found
}

/// What a run was asked to do.
#[derive(Debug, Clone)]
pub struct Options {
    pub repos_dir: std::path::PathBuf,
    pub tags_dir: std::path::PathBuf,
    pub jurisdictions: Vec<Jurisdiction>,
    pub session: Option<String>,
    /// Bills by identifier (`HB 1`) or folder name (`HB0001`), any case.
    pub bills: Vec<String>,
    /// Only bills this tag matched (`govbot tag`).
    pub tag: Option<String>,
    pub limit: Option<usize>,
    /// Every bill in scope, with no `--bill`, `--tag` or `--limit`. A whole state is a long run
    /// on a real model, so it has to be asked for.
    pub all: bool,
    pub force: bool,
    pub dry_run: bool,
    pub max_prompt_chars: usize,
}

/// One line of progress.
#[derive(Debug, Clone)]
pub struct Event {
    pub state: String,
    pub session: String,
    pub bill: String,
    /// `written`, `fresh` (already summarized), `no_text`, `rejected`, `failed`, `would_run` (dry run).
    pub status: &'static str,
    pub detail: Option<String>,
    pub millis: u128,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub written: usize,
    pub fresh: usize,
    pub no_text: usize,
    pub rejected: usize,
    pub failed: usize,
    pub would_run: usize,
}

fn wanted(bills: &[String]) -> BTreeSet<String> {
    bills.iter().map(|b| b.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase()).collect()
}

fn is_fresh(entry: &SummaryEntry, model: &str, text_hash: &str) -> bool {
    entry.prompt_version == PROMPT_VERSION && entry.model == model && entry.text_hash == text_hash
}

/// Summarize the bills `options` selects with `backend`, calling `progress` for each.
pub fn run(options: &Options, backend: &dyn Backend, progress: &mut dyn FnMut(&Event)) -> Result<Report> {
    if options.bills.is_empty() && options.tag.is_none() && options.limit.is_none() && !options.all {
        bail!(
            "Say which bills: --bill HB1 (repeatable), --tag NAME (the bills a tag matched), --limit N, or --all for every bill in scope. \
             Summaries take a model seconds to minutes each, so a whole state is never the default."
        );
    }
    let model = backend.model();
    let by_name = wanted(&options.bills);
    let mut report = Report::default();
    let mut remaining = options.limit;
    let mut failures_in_a_row = 0usize;

    'jurisdictions: for jurisdiction in &options.jurisdictions {
        let mut sessions = scan::sessions(&options.repos_dir, jurisdiction);
        if let Some(wanted_session) = &options.session {
            sessions.retain(|s| s == wanted_session);
        }
        for session_id in sessions {
            let tag_scores = match &options.tag {
                Some(tag) => match TagScores::load_topic(&options.tags_dir, jurisdiction, &session_id, tag)? {
                    Some(scores) => Some(scores),
                    None => continue, // this session was never scored for the tag
                },
                None => None,
            };
            let mut file = summary::load(&options.tags_dir, jurisdiction, &session_id)?.unwrap_or_default();
            // What this run changed since it last saved: merged into the file as it is on disk
            // then, so another writer's entries are kept.
            let mut pending: BTreeMap<String, SummaryEntry> = BTreeMap::new();
            let mut stop = false;

            scan::for_each_bill(&options.repos_dir, jurisdiction, Some(&session_id), |bill| {
                if !by_name.is_empty() {
                    let id = bill.identifier.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
                    if !by_name.contains(&id) && !by_name.contains(&bill.bill_id.to_lowercase()) {
                        return Ok(ControlFlow::Continue);
                    }
                }
                if let Some(scores) = &tag_scores {
                    if scores.applies_to(&bill) != Some(true) {
                        return Ok(ControlFlow::Continue);
                    }
                }
                if remaining == Some(0) {
                    stop = true;
                    return Ok(ControlFlow::Stop);
                }
                if let Some(left) = remaining.as_mut() {
                    *left -= 1;
                }

                let started = Instant::now();
                let key = bill.bill_id.clone();
                let event = |status: &'static str, detail: Option<String>| Event {
                    state: jurisdiction.locale.clone(),
                    session: session_id.clone(),
                    bill: bill.identifier.clone(),
                    status,
                    detail,
                    millis: started.elapsed().as_millis(),
                };

                let material = material_for(&bill);
                let built = material.as_ref().map(|m| build_prompt(&bill, m, options.max_prompt_chars));
                // What the cache compares: the text the model is given (nothing, for no text).
                let text_hash = hash_text(built.as_ref().map(|b| b.prompt.text.as_str()).unwrap_or(""));
                if !options.force && file.summaries.get(&key).is_some_and(|entry| is_fresh(entry, &model, &text_hash)) {
                    report.fresh += 1;
                    progress(&event("fresh", None));
                    return Ok(ControlFlow::Continue);
                }

                let (Some(material), Some(built)) = (material, built) else {
                    if options.dry_run {
                        report.would_run += 1;
                        progress(&event("would_run", Some("no text: would record that".into())));
                        return Ok(ControlFlow::Continue);
                    }
                    let entry = entry_for(None, SOURCE_TEXT, Some(REASON_NO_TEXT), &model, &text_hash, 0, false);
                    file.summaries.insert(key.clone(), entry.clone());
                    pending.insert(key, entry);
                    report.no_text += 1;
                    progress(&event("no_text", None));
                    return Ok(ControlFlow::Continue);
                };
                if options.dry_run {
                    report.would_run += 1;
                    progress(&event("would_run", Some(format!("{} chars of {}", built.chars_read, material.source))));
                    return Ok(ControlFlow::Continue);
                }

                match backend.complete(&built.prompt) {
                    Err(error) => {
                        report.failed += 1;
                        failures_in_a_row += 1;
                        progress(&event("failed", Some(format!("{error:#}"))));
                        if failures_in_a_row >= MAX_CONSECUTIVE_FAILURES {
                            stop = true;
                            return Ok(ControlFlow::Stop);
                        }
                    }
                    Ok(raw) => {
                        failures_in_a_row = 0;
                        match parse_answer(&raw, &built.prompt.text) {
                            Parsed::Rejected(why) => {
                                report.rejected += 1;
                                progress(&event("rejected", Some(why)));
                            }
                            Parsed::Ok { headline, summary } => {
                                let entry = entry_for(Some((headline, summary)), material.source, None, &model, &text_hash, built.chars_read, built.truncated);
                                file.summaries.insert(key.clone(), entry.clone());
                                pending.insert(key, entry);
                                report.written += 1;
                                progress(&event("written", None));
                            }
                        }
                    }
                }
                if pending.len() >= SAVE_EVERY {
                    summary::merge_save(&options.tags_dir, jurisdiction, &session_id, &pending)?;
                    pending.clear();
                }
                Ok(ControlFlow::Continue)
            })?;

            if !pending.is_empty() {
                summary::merge_save(&options.tags_dir, jurisdiction, &session_id, &pending)?;
            }
            if failures_in_a_row >= MAX_CONSECUTIVE_FAILURES {
                bail!(
                    "{MAX_CONSECUTIVE_FAILURES} summaries failed in a row, so the model is probably not working. What was written so far is saved; fix the model and run again."
                );
            }
            if stop {
                break 'jurisdictions;
            }
        }
    }
    Ok(report)
}

fn entry_for(
    text: Option<(String, String)>,
    source: &str,
    reason: Option<&str>,
    model: &str,
    text_hash: &str,
    chars_read: usize,
    truncated: bool,
) -> SummaryEntry {
    let (headline, summary) = match text {
        Some((h, s)) => (Some(h), Some(s)),
        None => (None, None),
    };
    SummaryEntry {
        headline,
        summary,
        source: source.to_string(),
        reason: reason.map(str::to_string),
        model: model.to_string(),
        prompt_version: PROMPT_VERSION,
        text_hash: text_hash.to_string(),
        chars_read,
        truncated,
        generated_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    }
}

/// `summarize` has no model of its own to pick yet; this is where `--backend` is read.
pub fn backend_named(name: &str) -> Result<Box<dyn Backend>> {
    match name {
        "fake" => Ok(Box::new(FakeBackend)),
        "auto" | "ollama" | "embedded" => bail!(
            "The `{name}` backend is not built yet. For now `--backend fake` runs the whole path without a model (its summaries only repeat the bill's first sentence); a real model comes in a later release."
        ),
        other => bail!("Unknown backend {other:?}. Use `fake` (the others are not built yet)."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_at_a_word_and_a_short_one_is_left_alone() {
        let (short, cut_short) = cut("  A short bill.  ", 100);
        assert_eq!((short.as_str(), cut_short), ("A short bill.", false));
        let long = "word ".repeat(1000);
        let (head, was_cut) = cut(&long, 101);
        assert!(was_cut);
        assert!(head.chars().count() <= 101);
        assert!(head.ends_with("word"), "ends on a whole word: {head:?}");
    }

    #[test]
    fn a_fenced_or_plain_answer_is_read_and_checked() {
        let source = "The bill raises the fee to 25 dollars for 1,200 counties.";
        let ok = r#"{"headline": "Fee goes up", "summary": "Raises the fee to 25 dollars."}"#;
        assert!(matches!(parse_answer(ok, source), Parsed::Ok { .. }));
        let fenced = format!("```json\n{ok}\n```");
        assert!(matches!(parse_answer(&fenced, source), Parsed::Ok { .. }));
        // 1,200 is in the source as written; a trailing full stop is not part of the number.
        let with_commas = r#"{"headline": "Fee", "summary": "It covers 1,200 counties."}"#;
        assert!(matches!(parse_answer(with_commas, source), Parsed::Ok { .. }));
    }

    #[test]
    fn empty_broken_or_inventive_answers_are_dropped() {
        let source = "The bill raises the fee to 25 dollars.";
        for (raw, why) in [
            ("{}", "no summary"),
            ("", "not JSON"),
            ("not json at all", "not JSON"),
            (r#"{"headline": "", "summary": "Raises a fee."}"#, "no headline"),
            (r#"{"headline": "Fee", "summary": "Raises the fee to 30 dollars."}"#, "which is not in the bill"),
        ] {
            match parse_answer(raw, source) {
                Parsed::Rejected(reason) => assert!(reason.contains(why), "{raw:?}: {reason}"),
                other => panic!("{raw:?} should be rejected, got {other:?}"),
            }
        }
        let long = format!(r#"{{"headline": "H", "summary": "{}"}}"#, "x".repeat(600));
        assert!(matches!(parse_answer(&long, source), Parsed::Rejected(_)));
    }

    #[test]
    fn the_fake_backend_answers_from_the_text_and_passes_the_checks() {
        let text = "Counties must report budgets each year. More detail follows.";
        let prompt = Prompt { system: SYSTEM_PROMPT.into(), user: text.into(), text: text.into() };
        let raw = FakeBackend.complete(&prompt).unwrap();
        match parse_answer(&raw, text) {
            Parsed::Ok { summary, headline } => {
                assert_eq!(summary, "Counties must report budgets each year.");
                assert_eq!(headline, "Counties must report budgets each year. More detail");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_instructions_stay_small_enough_to_leave_room_for_the_bill() {
        assert!(SYSTEM_PROMPT.chars().count() < 2_000);
    }
}
