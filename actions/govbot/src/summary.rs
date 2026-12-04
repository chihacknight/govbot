//! Bill summaries made by `govbot summarize` and read by `govbot query`: the file format.
//!
//! One `summaries.json` per jurisdiction and session, beside the tag files:
//! `<tags_dir>/country:us/state:<x>/sessions/<session>/summaries/summaries.json`. It lives in
//! the workspace, never in a cloned data repo, so a `git pull` of the data can't touch it.
//! The file is a map from the bill's folder name (`HB0304`) to one [`SummaryEntry`].
//!
//! A summary is machine-written text about a bill. Everything that shows one (the Desktop
//! panel, the MCP server, `query`) must say so: [`SummaryEntry::view`] is the one shape they
//! get, carrying the label and the disclaimer with the text, so no caller has to remember.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::query::Jurisdiction;

/// Bumped when the file's shape changes in a way an older reader would misread.
pub const SUMMARY_FORMAT: u32 = 1;

/// What the reader is told with every summary.
pub const LABEL: &str = "AI summary";
pub const DISCLAIMER: &str =
    "Written by an AI model from the bill's text. It can be wrong or leave things out: read the bill itself before relying on it.";

/// What the model read.
pub const SOURCE_TEXT: &str = "text";
pub const SOURCE_ABSTRACT: &str = "abstract";

/// Why an entry has no summary.
pub const REASON_NO_TEXT: &str = "no_text";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SummaryEntry {
    /// A short headline. `None` with `summary` when nothing could be written (see `reason`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// `text` (the extracted bill text) or `abstract` (the official abstract, when there is no
    /// text). Never the title alone.
    pub source: String,
    /// Why there is no summary (`no_text`). Kept so a re-run doesn't try again until the
    /// bill's text changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The model that wrote it, e.g. `gemma3:4b`.
    pub model: String,
    /// Bumped when the prompt changes, so old summaries are rewritten on the next run.
    pub prompt_version: u32,
    /// sha256 of the exact text the model was given: when it changes, the entry is stale.
    pub text_hash: String,
    /// How many characters of the bill the model read, and whether the rest was cut off.
    pub chars_read: usize,
    pub truncated: bool,
    /// RFC 3339, UTC.
    pub generated_at: String,
}

impl SummaryEntry {
    /// The entry as shown to a person or to Claude: only when there is a summary to show, and
    /// always with its label, disclaimer, model and what it was based on.
    pub fn view(&self) -> Option<Value> {
        let summary = self.summary.as_deref().filter(|s| !s.trim().is_empty())?;
        let mut out = json!({
            "label": LABEL,
            "generated_by": "AI",
            "summary": summary,
            "based_on": if self.source == SOURCE_ABSTRACT { "the official abstract" } else { "the bill text" },
            "truncated": self.truncated,
            "model": self.model,
            "generated_at": self.generated_at,
            "disclaimer": DISCLAIMER,
        });
        if let Some(headline) = self.headline.as_deref().filter(|h| !h.trim().is_empty()) {
            out["headline"] = json!(headline);
        }
        Some(out)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SummaryFile {
    #[serde(default)]
    pub format: u32,
    #[serde(default)]
    pub summaries: BTreeMap<String, SummaryEntry>,
}

/// `<tags_dir>/country:us/state:<x>/sessions/<session>/summaries/summaries.json`.
pub fn file_path(tags_dir: &Path, jurisdiction: &Jurisdiction, session_id: &str) -> PathBuf {
    tags_dir
        .join(crate::layout::state_dir(jurisdiction.path_segment()))
        .join("sessions")
        .join(session_id)
        .join("summaries")
        .join("summaries.json")
}

/// The session's summaries. `Ok(None)` when there is no file (nothing summarized yet). A file
/// that exists but can't be read, or is newer than this build understands, is an error that
/// names it: treating it as empty would let the next `summarize` overwrite it.
pub fn load(tags_dir: &Path, jurisdiction: &Jurisdiction, session_id: &str) -> Result<Option<SummaryFile>> {
    let path = file_path(tags_dir, jurisdiction, session_id);
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => anyhow::bail!("Could not read summaries file {}: {error}", path.display()),
    };
    let file: SummaryFile = serde_json::from_str(&raw).with_context(|| {
        format!("Summaries file {} is not valid. Fix or delete it, then run `govbot summarize` again.", path.display())
    })?;
    if file.format > SUMMARY_FORMAT {
        anyhow::bail!(
            "Summaries file {} is format {}, newer than this govbot understands ({SUMMARY_FORMAT}). Update govbot.",
            path.display(),
            file.format
        );
    }
    Ok(Some(file))
}

/// Writes the file through a temporary sibling and a rename, so a reader (the Desktop panel)
/// never sees half a file and a crash leaves the old one.
pub fn save(tags_dir: &Path, jurisdiction: &Jurisdiction, session_id: &str, file: &SummaryFile) -> Result<()> {
    let path = file_path(tags_dir, jurisdiction, session_id);
    let dir = path.parent().context("summaries path has no folder")?;
    std::fs::create_dir_all(dir).with_context(|| format!("Could not create {}", dir.display()))?;
    let out = SummaryFile { format: SUMMARY_FORMAT, summaries: file.summaries.clone() };
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&out)?)
        .with_context(|| format!("Could not write {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("Could not replace {}", path.display()))?;
    Ok(())
}

/// The view of one bill's summary (see [`SummaryEntry::view`]), or `None`.
pub fn view_of(file: Option<&SummaryFile>, bill_id: &str) -> Option<Value> {
    file?.summaries.get(bill_id)?.view()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(summary: Option<&str>, source: &str) -> SummaryEntry {
        SummaryEntry {
            headline: summary.map(|_| "Headline".into()),
            summary: summary.map(str::to_string),
            source: source.into(),
            reason: summary.is_none().then(|| REASON_NO_TEXT.into()),
            model: "fake".into(),
            prompt_version: 1,
            text_hash: "abc".into(),
            chars_read: 10,
            truncated: false,
            generated_at: "2026-12-05T00:00:00Z".into(),
        }
    }

    #[test]
    fn the_view_always_carries_the_label_and_the_disclaimer() {
        let view = entry(Some("It does a thing."), SOURCE_TEXT).view().unwrap();
        assert_eq!(view["label"], "AI summary");
        assert_eq!(view["generated_by"], "AI");
        assert_eq!(view["based_on"], "the bill text");
        assert!(view["disclaimer"].as_str().unwrap().contains("can be wrong"));
        let abstract_view = entry(Some("x"), SOURCE_ABSTRACT).view().unwrap();
        assert_eq!(abstract_view["based_on"], "the official abstract");
    }

    #[test]
    fn an_entry_without_a_summary_shows_nothing() {
        assert!(entry(None, SOURCE_TEXT).view().is_none());
        assert!(entry(Some("   "), SOURCE_TEXT).view().is_none());
    }
}
